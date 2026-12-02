use std::sync::{Arc, Mutex};
use std::time::Instant;

use lavacrab_pluginkit::{Permission, Plugin, Setting, Settings, async_trait};
use serde_json::Value;
use tokio::time::timeout;

use crate::bindings::PluginPre;
use crate::manifest::{Capability, Manifest};
use crate::runtime::explain;
use crate::state::State;
use crate::{Shared, store};

/// An uploaded plugin, compiled and ready to run.
pub(crate) struct WasmPlugin {
    pub(crate) manifest: Arc<Manifest>,
    pre: PluginPre<State>,
    shared: Arc<Shared>,
    /// What `share` last returned, with the settings it was given and when.
    shared_value: Mutex<Option<(Instant, Settings, Option<Value>)>>,
}

/// Runs one export in a fresh sandbox, bounded by the host's time limit.
macro_rules! invoke {
    ($plugin:expr, $settings:expr, |$guest:ident, $store:ident| $call:expr) => {{
        let plugin = $plugin;
        let limits = &plugin.shared.limits;
        let run = async {
            let runtime = plugin.shared.runtime().map_err(|error| explain(&error))?;
            let (mut $store, instance) = runtime
                .start(
                    &plugin.pre,
                    plugin.manifest.clone(),
                    $settings,
                    plugin.shared.catalog.clone(),
                    limits,
                )
                .await
                .map_err(|error| explain(&error))?;
            let $guest = instance.lavacrab_plugin_guest();
            $call.await.map_err(|error| explain(&error))
        };
        // The engine's clock stops a busy plugin; this also stops one waiting on the host too long.
        match timeout(limits.timeout * 2, run).await {
            Ok(result) => result,
            Err(_) => Err("The plugin took too long and was stopped.".to_owned()),
        }
    }};
}

impl WasmPlugin {
    pub(crate) fn new(manifest: Manifest, pre: PluginPre<State>, shared: Arc<Shared>) -> Self {
        Self {
            manifest: Arc::new(manifest),
            pre,
            shared,
            shared_value: Mutex::new(None),
        }
    }

    pub(crate) async fn on_event(&self, settings: Settings, event: &str, payload: &str) -> Result<(), String> {
        invoke!(self, settings, |guest, store| guest
            .call_on_event(&mut store, event, payload))?
    }

    async fn installed_hook(&self, settings: Settings) -> Result<(), String> {
        invoke!(self, settings, |guest, store| guest.call_installed(&mut store))?
    }

    async fn uninstalling_hook(&self, settings: Settings) -> Result<(), String> {
        invoke!(self, settings, |guest, store| guest.call_uninstalling(&mut store))?
    }

    async fn share_hook(&self, settings: Settings) -> Result<Option<Value>, String> {
        let json = invoke!(self, settings, |guest, store| guest.call_share(&mut store))??;
        json.map(|json| {
            serde_json::from_str(&json).map_err(|error| format!("The plugin shared invalid JSON: {error}."))
        })
        .transpose()
    }
}

#[async_trait]
impl Plugin for WasmPlugin {
    fn key(&self) -> &str {
        &self.manifest.key
    }

    fn name(&self) -> &str {
        &self.manifest.name
    }

    fn description(&self) -> &str {
        &self.manifest.description
    }

    fn version(&self) -> &str {
        &self.manifest.version
    }

    fn author(&self) -> Option<&str> {
        self.manifest.author.as_deref()
    }

    fn url(&self) -> Option<&str> {
        self.manifest.url.as_deref()
    }

    fn requires(&self) -> Vec<&str> {
        self.manifest.requires.iter().map(String::as_str).collect()
    }

    fn settings(&self) -> Vec<Setting> {
        self.manifest.settings.clone()
    }

    fn permissions(&self) -> Vec<Permission> {
        let catalog = &self.shared.catalog;
        let capabilities = self.manifest.capabilities().map(|capability| match capability {
            Capability::Storage => Permission {
                key: "storage".to_owned(),
                description: "Keep its own data in the application's database".to_owned(),
            },
            Capability::Http(host) => Permission {
                description: if host == "*" {
                    "Send requests to any address on the internet".to_owned()
                } else {
                    format!("Send requests to {host}")
                },
                key: format!("http:{host}"),
            },
            Capability::Action(name) => Permission {
                description: catalog
                    .actions
                    .get(&name)
                    .map_or_else(String::new, |action| action.description.clone()),
                key: name,
            },
        });
        let events = self.manifest.events.iter().map(|event| Permission {
            key: format!("event:{event}"),
            description: catalog.events.get(event).cloned().unwrap_or_default(),
        });

        capabilities.chain(events).collect()
    }

    fn source(&self) -> &str {
        "wasm"
    }

    async fn installed(&self, settings: &Settings) -> laravel::Result<()> {
        self.installed_hook(settings.clone()).await.map_err(laravel::Error::msg)
    }

    async fn uninstalling(&self) -> laravel::Result<()> {
        let settings = Settings::default();
        self.uninstalling_hook(settings).await.map_err(laravel::Error::msg)?;
        store::forget_data(&self.manifest.key).await
    }

    /// Asks the plugin at most once per `share_for` while its settings stay the same, so pages
    /// don't wait on it. A plugin that fails shares nothing rather than breaking every page.
    async fn share(&self, settings: &Settings) -> laravel::Result<Option<Value>> {
        if let Some((at, used, value)) = self.shared_value.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            && used == settings
            && at.elapsed() < self.shared.limits.share_for
        {
            return Ok(value.clone());
        }

        let value = self.share_hook(settings.clone()).await.unwrap_or_else(|error| {
            tracing::warn!(plugin = self.manifest.key, "plugin share failed: {error}");
            None
        });
        *self.shared_value.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((Instant::now(), settings.clone(), value.clone()));

        Ok(value)
    }
}
