//! LavaCrab PluginKit: plugins that administrators install, turn on, configure and remove while a
//! Laravel for Rust application runs.
//!
//! A plugin is a type implementing [`Plugin`]. Listing it in [`PluginKit`] makes it *available*.
//! An administrator then installs it, which turns it on, and may turn it off, change its
//! [`Setting`]s, or uninstall it to forget them. The `plugins` table, which PluginKit's migration
//! creates, remembers each choice.
//!
//! ```ignore
//! Application::configure().with_providers(|providers| {
//!     providers.add(PluginKit::new().plugin(Announcements).plugin(Webhooks));
//! })
//! ```
//!
//! Plugins compiled into the application are listed with [`PluginKit::plugin`]. Plugins that come
//! and go while it runs, such as WebAssembly plugins an administrator uploads, come from a
//! [`PluginSource`] given to [`PluginKit::source`]; PluginKit treats both alike.
//!
//! PluginKit gives the application the state of every plugin and the actions on them; the
//! application draws the administration pages itself, so they look like the rest of it.

mod console;
mod settings;
mod store;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use serde::Serialize;
use serde_json::{Map, Value};

pub use async_trait::async_trait;

/// This crate's version, such as to show which plugin engine an application runs.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub use settings::{Choice, Setting, SettingKind, Settings, Text};

use crate::store::Record;

/// How long a process trusts what it last read from the `plugins` table. Changes made in the same
/// process show at once; this bounds how long other servers and queue workers take to notice them.
const FRESH_FOR: Duration = Duration::from_secs(5);

/// A feature the application can be extended with.
///
/// [`register`](Plugin::register) runs at startup for every plugin listed with
/// [`PluginKit::plugin`], installed or not, so routes, listeners and migrations it adds exist from
/// the start. Check [`enabled`] in them before doing anything.
#[async_trait]
pub trait Plugin: Send + Sync + 'static {
    /// A short, stable name such as `announcements`, used in the database and URLs.
    fn key(&self) -> &str;

    fn name(&self) -> &str;

    /// One or two sentences on what the plugin does.
    fn description(&self) -> &str;

    /// The plugin's version, such as `env!("CARGO_PKG_VERSION")`.
    fn version(&self) -> &str;

    fn author(&self) -> Option<&str> {
        None
    }

    /// Where to read more about the plugin.
    fn url(&self) -> Option<&str> {
        None
    }

    /// Keys of the plugins that must be on before this one can be.
    fn requires(&self) -> Vec<&str> {
        Vec::new()
    }

    /// What an administrator can set, in the order the form shows it.
    fn settings(&self) -> Vec<Setting> {
        Vec::new()
    }

    /// What the plugin may do in the application, for an administrator to review before
    /// installing it. Compiled plugins may do anything and usually list nothing.
    fn permissions(&self) -> Vec<Permission> {
        Vec::new()
    }

    /// Where the plugin comes from, such as `bundled` for one compiled into the application or
    /// `wasm` for an uploaded WebAssembly plugin.
    fn source(&self) -> &str {
        "bundled"
    }

    /// Adds the plugin's routes, listeners, commands or migrations to the application. Runs only
    /// for plugins listed with [`PluginKit::plugin`].
    fn register(&self, _app: &mut Registrar) {}

    /// Runs once the plugin is installed, such as to add the records it starts with.
    async fn installed(&self, _settings: &Settings) -> laravel::Result<()> {
        Ok(())
    }

    /// Runs before the plugin is uninstalled, such as to remove what it stored. An error keeps it installed.
    async fn uninstalling(&self) -> laravel::Result<()> {
        Ok(())
    }

    /// What the plugin hands to every page while it is on, such as a banner's text. The
    /// application decides how to pass it on, for example as a shared Inertia prop.
    async fn share(&self, _settings: &Settings) -> laravel::Result<Option<Value>> {
        Ok(None)
    }
}

/// Plugins that come and go while the application runs, such as uploaded ones.
///
/// PluginKit asks for the list whenever it needs it, so a source should keep its plugins loaded
/// and answer quickly. A plugin whose key is already taken, by a listed plugin or an earlier
/// source, is left out.
#[async_trait]
pub trait PluginSource: Send + Sync + 'static {
    /// The plugins on offer now.
    async fn plugins(&self) -> laravel::Result<Vec<Arc<dyn Plugin>>>;

    /// Adds what the source needs to the application, such as its migrations and its own instance.
    fn register(&self, _app: &mut Registrar) {}
}

/// Something a plugin may do in the application, as an administrator reviews it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Permission {
    /// A stable name, such as `storage` or `http:hooks.slack.com`.
    pub key: String,
    /// What it allows, in words, such as "Send requests to hooks.slack.com".
    pub description: String,
}

/// Where a plugin stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Offered by the application but not installed.
    Available,
    /// Installed and turned off; its settings are kept.
    Disabled,
    Enabled,
}

/// A plugin as an administration page shows it.
#[derive(Debug, Clone, Serialize)]
pub struct PluginInfo {
    pub key: String,
    pub name: String,
    pub description: String,
    pub version: String,
    /// The version that was installed or last configured, when it differs from `version`.
    pub installed_version: Option<String>,
    pub author: Option<String>,
    pub url: Option<String>,
    /// Where the plugin comes from, such as `bundled` or `wasm`.
    pub source: String,
    pub status: Status,
    pub requires: Vec<String>,
    /// Required plugins that are not on, which keep this one from turning on.
    pub missing: Vec<String>,
    /// Plugins that are on and require this one, which keep it from turning off.
    pub needed_by: Vec<String>,
    pub permissions: Vec<Permission>,
    pub settings: Vec<Setting>,
    /// The settings in effect, defaults included.
    pub values: Settings,
}

/// Why an action on a plugin didn't happen.
#[derive(Debug, thiserror::Error)]
pub enum Problem {
    #[error("There's no plugin called {0}.")]
    Unknown(String),
    #[error("The plugin isn't installed.")]
    NotInstalled,
    #[error("The plugin is already installed.")]
    AlreadyInstalled,
    /// The keys of required plugins that are off.
    #[error("Turn on {} first.", .0.join(", "))]
    Requires(Vec<String>),
    /// The keys of plugins that are on and need this one.
    #[error("{} need this plugin.", .0.join(", "))]
    NeededBy(Vec<String>),
    /// A message for each setting that was refused, by its key.
    #[error("Some settings need another look.")]
    Invalid(BTreeMap<String, &'static str>),
    #[error("{0}")]
    Failed(laravel::Error),
}

impl From<laravel::Error> for Problem {
    fn from(error: laravel::Error) -> Self {
        Self::Failed(error)
    }
}

/// The plugins an application offers, and the service provider that registers them.
#[derive(Clone)]
pub struct PluginKit {
    inner: Arc<Inner>,
}

struct Inner {
    plugins: Vec<Arc<dyn Plugin>>,
    sources: Vec<Arc<dyn PluginSource>>,
    records: RwLock<Option<(Instant, HashMap<String, Record>)>>,
}

impl Default for PluginKit {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginKit {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                plugins: Vec::new(),
                sources: Vec::new(),
                records: RwLock::new(None),
            }),
        }
    }

    /// Offers `plugin` to administrators. Keys must be unique.
    pub fn plugin(mut self, plugin: impl Plugin) -> Self {
        let inner = Arc::get_mut(&mut self.inner).expect("list plugins before registering PluginKit");
        assert!(
            inner.plugins.iter().all(|listed| listed.key() != plugin.key()),
            "two plugins share the key `{}`",
            plugin.key()
        );
        inner.plugins.push(Arc::new(plugin));
        self
    }

    /// Offers the plugins `source` has, alongside the listed ones.
    pub fn source(mut self, source: impl PluginSource) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("add sources before registering PluginKit")
            .sources
            .push(Arc::new(source));
        self
    }

    /// Every plugin on offer with where it stands: the listed ones in the order they were
    /// listed, then those from each source.
    pub async fn list(&self) -> laravel::Result<Vec<PluginInfo>> {
        let plugins = self.plugins().await?;
        let records = self.records().await?;

        Ok(plugins
            .iter()
            .map(|plugin| describe(plugin.as_ref(), &plugins, &records))
            .collect())
    }

    pub async fn find(&self, key: &str) -> Result<PluginInfo, Problem> {
        let plugins = self.plugins().await?;
        let plugin = named(&plugins, key)?;
        let records = self.records().await?;

        Ok(describe(plugin.as_ref(), &plugins, &records))
    }

    /// Whether the plugin is installed and on.
    pub async fn is_enabled(&self, key: &str) -> laravel::Result<bool> {
        Ok(self.records().await?.get(key).is_some_and(|record| record.enabled))
    }

    /// The settings of a plugin that is on, defaults included.
    pub async fn settings(&self, key: &str) -> laravel::Result<Option<Settings>> {
        let plugins = self.plugins().await?;
        let Ok(plugin) = named(&plugins, key) else {
            return Ok(None);
        };
        let records = self.records().await?;

        Ok(records
            .get(key)
            .filter(|record| record.enabled)
            .map(|record| Settings::resolve(&plugin.settings(), &record.settings)))
    }

    /// What each plugin that is on hands to every page, by key.
    pub async fn shared(&self) -> laravel::Result<Map<String, Value>> {
        let records = self.records().await?;
        let mut shared = Map::new();
        for plugin in self.plugins().await? {
            let Some(record) = records.get(plugin.key()).filter(|record| record.enabled) else {
                continue;
            };
            let settings = Settings::resolve(&plugin.settings(), &record.settings);
            if let Some(value) = plugin.share(&settings).await? {
                shared.insert(plugin.key().to_owned(), value);
            }
        }

        Ok(shared)
    }

    /// Installs the plugin with its default settings and turns it on.
    pub async fn install(&self, key: &str) -> Result<(), Problem> {
        let plugins = self.plugins().await?;
        let plugin = named(&plugins, key)?;
        let records = self.records().await?;
        if records.contains_key(key) {
            return Err(Problem::AlreadyInstalled);
        }
        ensure_requirements(plugin.as_ref(), &records)?;

        let settings = Settings::resolve(&plugin.settings(), &Map::new());
        store::insert(key, plugin.version(), &settings.clone().into_map()).await?;
        self.forget();
        if let Err(error) = plugin.installed(&settings).await {
            // Half an installation would be worse than none.
            store::delete(key).await?;
            self.forget();
            return Err(error.into());
        }

        Ok(())
    }

    pub async fn enable(&self, key: &str) -> Result<(), Problem> {
        let plugins = self.plugins().await?;
        let plugin = named(&plugins, key)?;
        let records = self.records().await?;
        if !records.contains_key(key) {
            return Err(Problem::NotInstalled);
        }
        ensure_requirements(plugin.as_ref(), &records)?;

        store::set_enabled(key, plugin.version(), true).await?;
        self.forget();

        Ok(())
    }

    /// Turns the plugin off and keeps its settings.
    pub async fn disable(&self, key: &str) -> Result<(), Problem> {
        let plugins = self.plugins().await?;
        let plugin = named(&plugins, key)?;
        let records = self.records().await?;
        if !records.contains_key(key) {
            return Err(Problem::NotInstalled);
        }
        ensure_unneeded(key, &plugins, &records)?;

        store::set_enabled(key, plugin.version(), false).await?;
        self.forget();

        Ok(())
    }

    /// Removes the plugin and forgets its settings.
    pub async fn uninstall(&self, key: &str) -> Result<(), Problem> {
        let plugins = self.plugins().await?;
        let plugin = named(&plugins, key)?;
        let records = self.records().await?;
        if !records.contains_key(key) {
            return Err(Problem::NotInstalled);
        }
        ensure_unneeded(key, &plugins, &records)?;

        plugin.uninstalling().await?;
        store::delete(key).await?;
        self.forget();

        Ok(())
    }

    /// Saves new settings, given as submitted, once each passes its checks.
    pub async fn configure(&self, key: &str, input: &Map<String, Value>) -> Result<Settings, Problem> {
        let plugins = self.plugins().await?;
        let plugin = named(&plugins, key)?;
        if !self.records().await?.contains_key(key) {
            return Err(Problem::NotInstalled);
        }
        let settings = Settings::validate(&plugin.settings(), input).map_err(Problem::Invalid)?;

        store::set_settings(key, plugin.version(), &settings.clone().into_map()).await?;
        self.forget();

        Ok(settings)
    }

    /// Whether a plugin is installed, on or off, such as before a source lets one go.
    pub async fn is_installed(&self, key: &str) -> laravel::Result<bool> {
        Ok(self.records().await?.contains_key(key))
    }

    /// The listed plugins, then each source's plugins whose keys are still free.
    async fn plugins(&self) -> laravel::Result<Vec<Arc<dyn Plugin>>> {
        let mut plugins = self.inner.plugins.clone();
        for source in &self.inner.sources {
            for plugin in source.plugins().await? {
                if plugins.iter().all(|taken| taken.key() != plugin.key()) {
                    plugins.push(plugin);
                }
            }
        }

        Ok(plugins)
    }

    async fn records(&self) -> laravel::Result<HashMap<String, Record>> {
        if let Some((read_at, records)) = self
            .inner
            .records
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            && read_at.elapsed() < FRESH_FOR
        {
            return Ok(records.clone());
        }

        let records = store::load().await?;
        *self.inner.records.write().unwrap_or_else(|error| error.into_inner()) =
            Some((Instant::now(), records.clone()));

        Ok(records)
    }

    fn forget(&self) {
        *self.inner.records.write().unwrap_or_else(|error| error.into_inner()) = None;
    }
}

fn named(plugins: &[Arc<dyn Plugin>], key: &str) -> Result<Arc<dyn Plugin>, Problem> {
    plugins
        .iter()
        .find(|plugin| plugin.key() == key)
        .cloned()
        .ok_or_else(|| Problem::Unknown(key.to_owned()))
}

fn describe(plugin: &dyn Plugin, plugins: &[Arc<dyn Plugin>], records: &HashMap<String, Record>) -> PluginInfo {
    let record = records.get(plugin.key());
    let schema = plugin.settings();
    let empty = Map::new();

    PluginInfo {
        key: plugin.key().to_owned(),
        name: plugin.name().to_owned(),
        description: plugin.description().to_owned(),
        version: plugin.version().to_owned(),
        installed_version: record
            .map(|record| record.version.clone())
            .filter(|version| version != plugin.version()),
        author: plugin.author().map(str::to_owned),
        url: plugin.url().map(str::to_owned),
        source: plugin.source().to_owned(),
        status: match record {
            None => Status::Available,
            Some(record) if record.enabled => Status::Enabled,
            Some(_) => Status::Disabled,
        },
        requires: plugin.requires().into_iter().map(str::to_owned).collect(),
        missing: missing_requirements(plugin, records),
        needed_by: dependents(plugin.key(), plugins, records),
        permissions: plugin.permissions(),
        values: Settings::resolve(&schema, record.map_or(&empty, |record| &record.settings)),
        settings: schema,
    }
}

fn ensure_requirements(plugin: &dyn Plugin, records: &HashMap<String, Record>) -> Result<(), Problem> {
    let missing = missing_requirements(plugin, records);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Problem::Requires(missing))
    }
}

fn ensure_unneeded(key: &str, plugins: &[Arc<dyn Plugin>], records: &HashMap<String, Record>) -> Result<(), Problem> {
    let dependents = dependents(key, plugins, records);
    if dependents.is_empty() {
        Ok(())
    } else {
        Err(Problem::NeededBy(dependents))
    }
}

/// The plugins that are on and require `key`.
fn dependents(key: &str, plugins: &[Arc<dyn Plugin>], records: &HashMap<String, Record>) -> Vec<String> {
    plugins
        .iter()
        .filter(|plugin| plugin.requires().contains(&key))
        .filter(|plugin| records.get(plugin.key()).is_some_and(|record| record.enabled))
        .map(|plugin| plugin.key().to_owned())
        .collect()
}

fn missing_requirements(plugin: &dyn Plugin, records: &HashMap<String, Record>) -> Vec<String> {
    plugin
        .requires()
        .into_iter()
        .filter(|required| !records.get(*required).is_some_and(|record| record.enabled))
        .map(str::to_owned)
        .collect()
}

/// Whether the plugin is installed and on, for code outside a handler such as a listener.
pub async fn enabled(key: &str) -> laravel::Result<bool> {
    laravel::resolve::<PluginKit>().await?.is_enabled(key).await
}

laravel::db::migrations!(fn migrations = "database/migrations");

impl ServiceProvider for PluginKit {
    fn register(&self, app: &mut Registrar) {
        // A required plugin may come from a source, which can't be checked before the app runs.
        if self.inner.sources.is_empty() {
            for plugin in &self.inner.plugins {
                for required in plugin.requires() {
                    assert!(
                        self.inner.plugins.iter().any(|listed| listed.key() == required),
                        "the plugin `{}` requires `{required}`, which isn't listed",
                        plugin.key()
                    );
                }
            }
        }

        app.instance(self.clone());
        app.migrations().add(migrations());
        console::register(app);
        for source in &self.inner.sources {
            source.register(app);
        }
        for plugin in &self.inner.plugins {
            plugin.register(app);
        }
    }
}
