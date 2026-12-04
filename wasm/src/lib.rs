//! WebAssembly plugins for LavaCrab PluginKit.
//!
//! [`WasmHost`] lets administrators upload plugins compiled to WebAssembly components, written in
//! any language that targets the `lavacrab:plugin` world (see `wit/plugin.wit`). Each uploaded
//! plugin shows up in PluginKit like a compiled one: it is installed, turned on and off,
//! configured and uninstalled the same way.
//!
//! A plugin runs in a sandbox with no files, environment or network. It reaches the application
//! only through what it lists in its manifest and an administrator approves on installing it:
//!
//! - **events** the application sends, which it names with [`WasmHost::event`],
//! - **actions** the application offers, which it names with [`WasmHost::action`],
//! - `storage`, a small store of its own,
//! - `http:<host>`, requests to the hosts it names.
//!
//! ```ignore
//! let wasm = WasmHost::new()
//!     .event("issue.created", "When someone reports an issue")
//!     .action("issues.comment", "Comment on issues", comment_on_issue);
//!
//! Application::configure().with_providers(|providers| {
//!     providers.add(PluginKit::new().plugin(Announcements).source(wasm));
//! });
//!
//! // Later, wherever the event happens:
//! laravel::resolve::<WasmHost>().await?.emit("issue.created", &issue).await?;
//! ```

mod manifest;
mod network;
mod plugin;
mod runtime;
mod state;
mod store;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use laravel::container::Registrar;
use lavacrab_pluginkit::{Plugin, PluginKit, PluginSource, async_trait};
use serde::Serialize;
use serde_json::Value;

pub use manifest::Manifest;

use crate::plugin::WasmPlugin;
use crate::runtime::{Runtime, explain};

mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "plugin",
        imports: { default: async },
        exports: { default: async },
    });
}

/// The WIT package plugins are built against. Plugins built for another major version are refused.
pub const WIT_PACKAGE: &str = "lavacrab:plugin@0.1.0";

/// This crate's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How long a process trusts its list of uploaded plugins before checking for changes made by
/// another server.
const FRESH_FOR: Duration = Duration::from_secs(5);

/// A request from a plugin to one of the application's actions.
#[derive(Debug, Clone)]
pub struct Call {
    /// The key of the plugin asking.
    pub plugin: String,
    /// What the plugin sent, as JSON.
    pub payload: Value,
}

type Handler = Arc<dyn Fn(Call) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> + Send + Sync>;

pub(crate) struct Action {
    pub(crate) description: String,
    pub(crate) handler: Handler,
}

/// The events and actions an application offers plugins.
#[derive(Default)]
pub(crate) struct Catalog {
    pub(crate) events: HashMap<String, String>,
    pub(crate) actions: HashMap<String, Action>,
    /// Whether plugins may reach loopback, private and link-local addresses.
    pub(crate) private_network: bool,
}

/// How much a plugin may use on each call.
#[derive(Debug, Clone)]
pub struct Limits {
    memory: usize,
    timeout: Duration,
    upload: usize,
    share_for: Duration,
}

/// Shown as `{"memory": bytes, "timeout_ms": .., "upload": bytes, "share_for_ms": ..}`, such as for
/// a page that tells administrators what plugins may use.
impl serde::Serialize for Limits {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let mut limits = serializer.serialize_struct("Limits", 4)?;
        limits.serialize_field("memory", &self.memory)?;
        limits.serialize_field("timeout_ms", &self.timeout.as_millis())?;
        limits.serialize_field("upload", &self.upload)?;
        limits.serialize_field("share_for_ms", &self.share_for.as_millis())?;
        limits.end()
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory: 32 * 1024 * 1024,
            timeout: Duration::from_secs(2),
            upload: 10 * 1024 * 1024,
            share_for: Duration::from_secs(60),
        }
    }
}

impl Limits {
    /// The most memory a call may use, in bytes. 32 MiB unless changed.
    pub fn memory(mut self, bytes: usize) -> Self {
        self.memory = bytes;
        self
    }

    /// How long a call may run. Two seconds unless changed.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The largest plugin that can be uploaded, in bytes. 10 MiB unless changed.
    pub fn upload(mut self, bytes: usize) -> Self {
        self.upload = bytes;
        self
    }

    /// How long what a plugin shares with every page is reused before asking it again. A minute
    /// unless changed; saving its settings asks again at once.
    pub fn share_for(mut self, duration: Duration) -> Self {
        self.share_for = duration;
        self
    }
}

/// Why an upload or removal didn't happen.
#[derive(Debug, thiserror::Error)]
pub enum WasmError {
    #[error("The plugin is larger than {0} bytes.")]
    TooLarge(usize),
    #[error("This isn't a WebAssembly component built for LavaCrab PluginKit: {0}")]
    NotAComponent(String),
    #[error("The plugin's manifest needs another look: {0}")]
    Manifest(String),
    #[error("The plugin asks for `{0}`, which this application doesn't offer.")]
    UnknownCapability(String),
    #[error("The plugin listens for `{0}`, which this application doesn't send.")]
    UnknownEvent(String),
    #[error("Another plugin already uses the key `{0}`.")]
    KeyTaken(String),
    #[error("There's no uploaded plugin called {0}.")]
    Unknown(String),
    #[error("Uninstall the plugin before removing it.")]
    Installed,
    #[error("{0}")]
    Failed(laravel::Error),
}

impl From<laravel::Error> for WasmError {
    fn from(error: laravel::Error) -> Self {
        Self::Failed(error)
    }
}

/// How one plugin handled an event.
#[derive(Debug, Clone, Serialize)]
pub struct Delivery {
    pub plugin: String,
    /// Why the plugin failed, if it did.
    pub error: Option<String>,
}

/// Runs uploaded WebAssembly plugins and offers them to PluginKit as a [`PluginSource`].
#[derive(Clone)]
pub struct WasmHost {
    shared: Arc<Shared>,
}

pub(crate) struct Shared {
    pub(crate) catalog: Arc<Catalog>,
    pub(crate) limits: Limits,
    /// Built on first use, so an application that never loads a plugin never starts the compiler.
    runtime: OnceLock<Result<Runtime, String>>,
    loaded: RwLock<Option<Loaded>>,
}

#[derive(Clone)]
struct Loaded {
    /// When the list was last compared with the database; none once a change here made it stale.
    checked_at: Option<Instant>,
    /// Each plugin with the time its upload last changed, in upload order.
    plugins: Vec<(String, String, Arc<WasmPlugin>)>,
}

impl Shared {
    pub(crate) fn runtime(&self) -> wasmtime::Result<&Runtime> {
        self.runtime
            .get_or_init(|| Runtime::new().map_err(|error| format!("{error:#}")))
            .as_ref()
            .map_err(|error| wasmtime::Error::msg(error.clone()))
    }
}

impl Default for WasmHost {
    fn default() -> Self {
        Self::new()
    }
}

impl WasmHost {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                catalog: Arc::new(Catalog::default()),
                limits: Limits::default(),
                runtime: OnceLock::new(),
                loaded: RwLock::new(None),
            }),
        }
    }

    fn configure(mut self, change: impl FnOnce(&mut Shared)) -> Self {
        change(Arc::get_mut(&mut self.shared).expect("configure WasmHost before registering it"));
        self
    }

    /// Names an event the application sends, with what it means for an administrator reviewing a
    /// plugin, such as "When someone reports an issue".
    pub fn event(self, name: impl Into<String>, description: impl Into<String>) -> Self {
        self.configure(|shared| {
            Arc::get_mut(&mut shared.catalog)
                .expect("catalog is shared only after registration")
                .events
                .insert(name.into(), description.into());
        })
    }

    /// Offers plugins an action, such as `issues.comment`. A plugin that lists the action's name
    /// in its capabilities may call it with a JSON payload, and gets the handler's answer back.
    ///
    /// The names `storage` and anything starting with `http:` are taken by the built-in capabilities.
    pub fn action<F, Fut>(self, name: impl Into<String>, description: impl Into<String>, handler: F) -> Self
    where
        F: Fn(Call) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Value, String>> + Send + 'static,
    {
        let name = name.into();
        assert!(
            name != "storage" && !name.starts_with("http:"),
            "the action name `{name}` is taken by a built-in capability"
        );
        let handler: Handler = Arc::new(move |call| Box::pin(handler(call)));
        self.configure(|shared| {
            Arc::get_mut(&mut shared.catalog)
                .expect("catalog is shared only after registration")
                .actions
                .insert(
                    name,
                    Action {
                        description: description.into(),
                        handler,
                    },
                );
        })
    }

    /// Lets plugins reach addresses on the server's own networks: loopback, private ranges and
    /// link-local addresses such as cloud metadata services. They are refused unless this is
    /// called, whatever host a plugin names. Call it only when plugins must reach internal
    /// services, and only for plugins you trust.
    pub fn allow_private_network(self) -> Self {
        self.configure(|shared| {
            Arc::get_mut(&mut shared.catalog)
                .expect("catalog is shared only after registration")
                .private_network = true;
        })
    }

    pub fn limits(self, limits: Limits) -> Self {
        self.configure(|shared| shared.limits = limits)
    }

    /// The limits every plugin runs under.
    pub fn sandbox(&self) -> &Limits {
        &self.shared.limits
    }

    /// Reads a plugin's manifest and checks it against what the application offers, without
    /// saving anything, such as to show an administrator what it asks for before uploading it.
    pub async fn inspect(&self, module: &[u8]) -> Result<Manifest, WasmError> {
        Ok(self.compile(module).await?.manifest.as_ref().clone())
    }

    /// Saves a plugin, which makes it available to install. Uploading a plugin with the key of an
    /// earlier upload replaces it and keeps its installation and settings.
    pub async fn upload(&self, module: Vec<u8>) -> Result<Manifest, WasmError> {
        let plugin = self.compile(&module).await?;
        let manifest = plugin.manifest.as_ref().clone();

        let kit = laravel::resolve::<PluginKit>().await?;
        if let Ok(existing) = kit.find(&manifest.key).await
            && existing.source != "wasm"
        {
            return Err(WasmError::KeyTaken(manifest.key));
        }

        let json = serde_json::to_string(&manifest).map_err(|error| laravel::Error::msg(error.to_string()))?;
        store::save(&manifest.key, &manifest.version, &json, &module).await?;
        self.forget();

        Ok(manifest)
    }

    /// Deletes an uploaded plugin and what it stored. It must be uninstalled first.
    pub async fn remove(&self, key: &str) -> Result<(), WasmError> {
        if !self.loaded().await?.iter().any(|plugin| plugin.manifest.key == key) {
            return Err(WasmError::Unknown(key.to_owned()));
        }
        if laravel::resolve::<PluginKit>().await?.is_installed(key).await? {
            return Err(WasmError::Installed);
        }

        store::delete(key).await?;
        self.forget();

        Ok(())
    }

    /// Whether any plugin that is on listens for `event`, such as to skip queueing it otherwise.
    pub async fn is_heard(&self, event: &str) -> laravel::Result<bool> {
        let kit = laravel::resolve::<PluginKit>().await?;
        for plugin in self.loaded().await? {
            if plugin.manifest.events.iter().any(|listened| listened == event)
                && kit.is_enabled(&plugin.manifest.key).await?
            {
                return Ok(true);
            }
        }

        Ok(false)
    }

    /// Hands an event to every plugin that is on and listens for it, one after another, and says
    /// how each did. A plugin that fails is logged and doesn't stop the others.
    ///
    /// Plugins run within the caller's request, so send events from a queued job when the
    /// person who caused them shouldn't wait.
    pub async fn emit(&self, event: &str, payload: &impl Serialize) -> laravel::Result<Vec<Delivery>> {
        debug_assert!(
            self.shared.catalog.events.contains_key(event),
            "the event `{event}` isn't named with WasmHost::event"
        );
        let payload = serde_json::to_string(payload).map_err(|error| laravel::Error::msg(error.to_string()))?;
        let kit = laravel::resolve::<PluginKit>().await?;

        let mut deliveries = Vec::new();
        for plugin in self.loaded().await? {
            if !plugin.manifest.events.iter().any(|listened| listened == event) {
                continue;
            }
            let Some(settings) = kit.settings(&plugin.manifest.key).await? else {
                continue;
            };
            let error = plugin.on_event(settings, event, &payload).await.err();
            if let Some(error) = &error {
                tracing::warn!(plugin = plugin.manifest.key, event, "plugin failed: {error}");
            }
            deliveries.push(Delivery {
                plugin: plugin.manifest.key.clone(),
                error,
            });
        }

        Ok(deliveries)
    }

    /// Compiles and links a module and reads its manifest.
    async fn compile(&self, module: &[u8]) -> Result<WasmPlugin, WasmError> {
        if module.len() > self.shared.limits.upload {
            return Err(WasmError::TooLarge(self.shared.limits.upload));
        }
        let shared = self.shared.clone();
        let bytes = module.to_vec();
        // Compiling is heavy work, best kept off the threads serving requests.
        let pre = tokio::task::spawn_blocking(move || -> wasmtime::Result<_> { shared.runtime()?.prepare(&bytes) })
            .await
            .map_err(|error| laravel::Error::msg(error.to_string()))?
            .map_err(|error| WasmError::NotAComponent(format!("{error:#}")))?;

        let runtime = self
            .shared
            .runtime()
            .map_err(|error| WasmError::NotAComponent(explain(&error)))?;
        // Describing itself, the plugin has no capabilities yet.
        let (mut store, instance) = runtime
            .start(
                &pre,
                Arc::new(Manifest::default()),
                Default::default(),
                self.shared.catalog.clone(),
                &self.shared.limits,
            )
            .await
            .map_err(|error| WasmError::NotAComponent(explain(&error)))?;
        let raw = instance
            .lavacrab_plugin_guest()
            .call_describe(&mut store)
            .await
            .map_err(|error| WasmError::Manifest(explain(&error)))?;

        let manifest = Manifest::read(raw, &self.shared.catalog)?;

        Ok(WasmPlugin::new(manifest, pre, self.shared.clone()))
    }

    /// The uploaded plugins, compiling those that are new or changed since the last look.
    async fn loaded(&self) -> laravel::Result<Vec<Arc<WasmPlugin>>> {
        let previous = self.shared.loaded.read().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(loaded) = &previous
            && loaded.checked_at.is_some_and(|at| at.elapsed() < FRESH_FOR)
        {
            return Ok(loaded.plugins.iter().map(|(_, _, plugin)| plugin.clone()).collect());
        }

        let mut plugins = Vec::new();
        for entry in store::entries().await? {
            let stamp = entry.updated_at.to_string();
            let known = previous.as_ref().and_then(|loaded| {
                loaded
                    .plugins
                    .iter()
                    .find(|(key, at, _)| *key == entry.key && *at == stamp)
                    .map(|(_, _, plugin)| plugin.clone())
            });
            let plugin = match known {
                Some(plugin) => plugin,
                None => match self.load(&entry.key).await {
                    Ok(Some(plugin)) => Arc::new(plugin),
                    Ok(None) => continue,
                    Err(error) => {
                        // One broken upload shouldn't hide the others.
                        tracing::error!(plugin = entry.key, "plugin failed to load: {error}");
                        continue;
                    }
                },
            };
            plugins.push((entry.key, stamp, plugin));
        }

        let list = plugins.iter().map(|(_, _, plugin)| plugin.clone()).collect();
        *self.shared.loaded.write().unwrap_or_else(|e| e.into_inner()) = Some(Loaded {
            checked_at: Some(Instant::now()),
            plugins,
        });

        Ok(list)
    }

    async fn load(&self, key: &str) -> Result<Option<WasmPlugin>, WasmError> {
        let Some(upload) = store::upload(key).await? else {
            return Ok(None);
        };
        let manifest: Manifest =
            serde_json::from_str(&upload.manifest).map_err(|error| laravel::Error::msg(error.to_string()))?;
        let shared = self.shared.clone();
        let pre =
            tokio::task::spawn_blocking(move || -> wasmtime::Result<_> { shared.runtime()?.prepare(&upload.module) })
                .await
                .map_err(|error| laravel::Error::msg(error.to_string()))?
                .map_err(|error| WasmError::NotAComponent(format!("{error:#}")))?;

        Ok(Some(WasmPlugin::new(manifest, pre, self.shared.clone())))
    }

    fn forget(&self) {
        let mut loaded = self.shared.loaded.write().unwrap_or_else(|e| e.into_inner());
        if let Some(loaded) = loaded.as_mut() {
            loaded.checked_at = None;
        }
    }
}

laravel::db::migrations!(fn migrations = "database/migrations");

#[async_trait]
impl PluginSource for WasmHost {
    async fn plugins(&self) -> laravel::Result<Vec<Arc<dyn Plugin>>> {
        Ok(self
            .loaded()
            .await?
            .into_iter()
            .map(|plugin| plugin as Arc<dyn Plugin>)
            .collect())
    }

    fn register(&self, app: &mut Registrar) {
        app.instance(self.clone());
        app.migrations().add(migrations());
    }
}
