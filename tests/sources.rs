mod support;

use std::sync::{Arc, RwLock};

use laravel::testing::prelude::*;
use lavacrab_pluginkit::{Permission, Plugin, PluginKit, PluginSource, Problem, Setting, Status, async_trait};
use serde_json::json;

/// A plugin known only while the application runs, its details owned rather than compiled in.
struct Uploaded {
    key: String,
    version: String,
    settings: Vec<Setting>,
}

#[async_trait]
impl Plugin for Uploaded {
    fn key(&self) -> &str {
        &self.key
    }

    fn name(&self) -> &str {
        "Uploaded"
    }

    fn description(&self) -> &str {
        "Came from a source."
    }

    fn version(&self) -> &str {
        &self.version
    }

    fn requires(&self) -> Vec<&str> {
        vec!["bundled"]
    }

    fn settings(&self) -> Vec<Setting> {
        self.settings.clone()
    }

    fn permissions(&self) -> Vec<Permission> {
        vec![Permission {
            key: "storage".to_owned(),
            description: "Keep its own data".to_owned(),
        }]
    }

    fn source(&self) -> &str {
        "shelf"
    }
}

struct Bundled;

#[async_trait]
impl Plugin for Bundled {
    fn key(&self) -> &str {
        "bundled"
    }

    fn name(&self) -> &str {
        "Bundled"
    }

    fn description(&self) -> &str {
        "Compiled in."
    }

    fn version(&self) -> &str {
        "1.0.0"
    }
}

/// A source whose plugins the tests change while the application runs.
#[derive(Clone, Default)]
struct Shelf(Arc<RwLock<Vec<Arc<dyn Plugin>>>>);

impl Shelf {
    fn put(&self, plugin: impl Plugin) {
        self.0.write().unwrap().push(Arc::new(plugin));
    }

    fn take(&self, key: &str) {
        self.0.write().unwrap().retain(|plugin| plugin.key() != key);
    }
}

#[async_trait]
impl PluginSource for Shelf {
    async fn plugins(&self) -> laravel::Result<Vec<Arc<dyn Plugin>>> {
        Ok(self.0.read().unwrap().clone())
    }
}

fn uploaded(key: &str, version: &str) -> Uploaded {
    let settings = serde_json::from_value(json!([
        { "key": "channel", "label": "Channel", "kind": "select",
          "options": [{ "value": "general", "label": "General" }, { "value": "alerts", "label": "Alerts" }],
          "default": "alerts" },
        { "key": "token", "label": "Token", "kind": "text", "required": true, "max": 8 },
        { "key": "loud", "label": "Loud", "kind": "toggle", "default": "not a flag" },
    ]))
    .unwrap();

    Uploaded {
        key: key.to_owned(),
        version: version.to_owned(),
        settings,
    }
}

#[laravel::test(app = create)]
async fn source_plugins_are_offered_and_managed_like_listed_ones(_app: Application) -> laravel::Result<()> {
    let kit = laravel::resolve::<PluginKit>().await?;
    let shelf = laravel::resolve::<Shelf>().await?;
    assert_eq!(kit.list().await?.len(), 1);

    shelf.put(uploaded("relay", "0.1.0"));
    // A source can't take a key that's already used.
    shelf.put(uploaded("bundled", "9.9.9"));

    let plugins = kit.list().await?;
    assert_eq!(
        plugins.iter().map(|plugin| plugin.key.as_str()).collect::<Vec<_>>(),
        ["bundled", "relay"]
    );
    let relay = &plugins[1];
    assert_eq!(relay.source, "shelf");
    assert_eq!(relay.permissions[0].key, "storage");
    assert_eq!(relay.missing, ["bundled"]);
    // Defaults read from JSON: a listed option is kept, a value that doesn't fit falls back.
    assert_eq!(relay.values.text("channel"), "alerts");
    assert!(!relay.values.flag("loud"));

    assert!(matches!(kit.install("relay").await, Err(Problem::Requires(missing)) if missing == ["bundled"]));
    kit.install("bundled").await.unwrap();
    kit.install("relay").await.unwrap();
    assert!(matches!(
        kit.configure("relay", &serde_json::from_value(json!({ "token": "far too long" })).unwrap()).await,
        Err(Problem::Invalid(errors)) if errors["token"] == "This is too long."
    ));
    assert!(matches!(kit.disable("bundled").await, Err(Problem::NeededBy(needed)) if needed == ["relay"]));
    assert!(kit.is_installed("relay").await?);

    // A new version of the same plugin keeps its installation.
    shelf.take("relay");
    shelf.put(uploaded("relay", "0.2.0"));
    let relay = kit.find("relay").await.unwrap();
    assert_eq!(relay.status, Status::Enabled);
    assert_eq!(relay.installed_version.as_deref(), Some("0.1.0"));

    Ok(())
}

fn create() -> Application {
    let shelf = Shelf::default();

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(move |providers| {
            providers.add(PluginKit::new().plugin(Bundled).source(Registered(shelf.clone())));
        })
        .with_env("DB_CONNECTION", "postgres")
        .with_env("DATABASE_URL", support::test_database())
        .refresh_database()
        .create()
}

/// Puts the shelf in the container, so the tests can reach the one PluginKit reads.
struct Registered(Shelf);

#[async_trait]
impl PluginSource for Registered {
    async fn plugins(&self) -> laravel::Result<Vec<Arc<dyn Plugin>>> {
        self.0.plugins().await
    }

    fn register(&self, app: &mut laravel::container::Registrar) {
        app.instance(self.0.clone());
    }
}
