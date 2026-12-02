mod support;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use laravel::http::client;
use laravel::testing::prelude::*;
use lavacrab_pluginkit::{Plugin, PluginKit, Status, async_trait};
use lavacrab_pluginkit_wasm::{Limits, WasmError, WasmHost};
use serde_json::{Map, Value, json};

/// Notes the `notes.add` action received, by test application.
type Notes = Arc<Mutex<Vec<Value>>>;

fn host(notes: Notes) -> WasmHost {
    WasmHost::new()
        .event("thing.happened", "When something happens")
        .event("misbehave", "When a test wants trouble")
        .action("notes.add", "Add notes", move |call| {
            let notes = notes.clone();
            async move {
                notes
                    .lock()
                    .unwrap()
                    .push(json!({ "plugin": call.plugin, "payload": call.payload }));
                Ok(json!({ "saved": true }))
            }
        })
        .limits(
            Limits::default()
                .timeout(Duration::from_millis(500))
                .memory(16 * 1024 * 1024)
                .share_for(Duration::ZERO),
        )
}

fn app_with(kit: PluginKit, notes: Notes) -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(move |providers| {
            providers.add(kit.source(host(notes)));
        })
        .with_env("DB_CONNECTION", "postgres")
        .with_env("DATABASE_URL", support::database())
        .refresh_database()
        .create()
}

static NOTES: OnceLock<Notes> = OnceLock::new();

fn create() -> Application {
    app_with(PluginKit::new(), NOTES.get_or_init(Notes::default).clone())
}

struct Squatter;

#[async_trait]
impl Plugin for Squatter {
    fn key(&self) -> &str {
        "probe"
    }

    fn name(&self) -> &str {
        "Squatter"
    }

    fn description(&self) -> &str {
        "Compiled in with the probe's key."
    }

    fn version(&self) -> &str {
        "1.0.0"
    }
}

fn create_with_squatter() -> Application {
    app_with(PluginKit::new().plugin(Squatter), Notes::default())
}

/// An application that offers nothing a plugin might ask for.
fn create_bare() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(PluginKit::new().source(WasmHost::new().event("misbehave", "Trouble")));
        })
        .with_env("DB_CONNECTION", "postgres")
        .with_env("DATABASE_URL", support::database())
        .refresh_database()
        .create()
}

async fn wasm() -> laravel::Result<laravel::container::Inject<WasmHost>> {
    laravel::resolve::<WasmHost>().await
}

async fn kit() -> laravel::Result<laravel::container::Inject<PluginKit>> {
    laravel::resolve::<PluginKit>().await
}

async fn misbehave(how: &str) -> laravel::Result<Option<String>> {
    let deliveries = wasm().await?.emit("misbehave", &json!({ "how": how })).await?;
    assert_eq!(deliveries.len(), 1);

    Ok(deliveries.into_iter().next().unwrap().error)
}

#[laravel::test(app = create)]
async fn an_uploaded_plugin_is_offered_installed_and_run(app: Application) -> laravel::Result<()> {
    let manifest = wasm().await?.upload(support::probe()).await.unwrap();
    assert_eq!(manifest.key, "probe");
    assert_eq!(manifest.version, "0.3.0");

    let probe = kit().await?.find("probe").await.unwrap();
    assert_eq!(probe.source, "wasm");
    assert_eq!(probe.status, Status::Available);
    assert_eq!(probe.values.text("greeting"), "Hello");
    let permissions: Vec<_> = probe
        .permissions
        .iter()
        .map(|p| (p.key.as_str(), p.description.as_str()))
        .collect();
    assert_eq!(
        permissions,
        [
            ("storage", "Keep its own data in the application's database"),
            ("notes.add", "Add notes"),
            ("http:api.example.com", "Send requests to api.example.com"),
            ("event:thing.happened", "When something happens"),
            ("event:misbehave", "When a test wants trouble"),
        ]
    );

    assert_eq!(
        serde_json::to_value(wasm().await?.sandbox()).unwrap(),
        json!({ "memory": 16 * 1024 * 1024, "timeout_ms": 500, "upload": 10 * 1024 * 1024, "share_for_ms": 0 })
    );

    // Events reach only plugins that are on.
    assert!(!wasm().await?.is_heard("thing.happened").await?);
    assert!(
        wasm()
            .await?
            .emit("thing.happened", &json!({ "name": "Ada" }))
            .await?
            .is_empty()
    );

    kit().await?.install("probe").await.unwrap();
    assert!(wasm().await?.is_heard("thing.happened").await?);
    app.assert_database_has(
        "wasm_plugin_data",
        json!({ "plugin": "probe", "key": "installed", "value": "yes" }),
    )
    .await;
    let settings: Map<String, Value> =
        serde_json::from_value(json!({ "greeting": "Welcome", "tone": "loud" })).unwrap();
    kit().await?.configure("probe", &settings).await.unwrap();

    let deliveries = wasm().await?.emit("thing.happened", &json!({ "name": "Ada" })).await?;
    assert_eq!(deliveries[0].plugin, "probe");
    assert_eq!(deliveries[0].error, None);
    wasm()
        .await?
        .emit("thing.happened", &json!({ "name": "Grace" }))
        .await?;
    let notes = NOTES.get().unwrap().lock().unwrap().clone();
    assert!(notes.contains(&json!({ "plugin": "probe", "payload": { "text": "Welcome Ada" } })));
    assert!(notes.contains(&json!({ "plugin": "probe", "payload": { "text": "Welcome Grace" } })));

    // Memory doesn't outlive a call; storage does.
    assert_eq!(
        kit().await?.shared().await?["probe"],
        json!({ "greeting": "Welcome", "count": 2 })
    );

    kit().await?.uninstall("probe").await.unwrap();
    app.assert_database_missing("wasm_plugin_data", json!({ "plugin": "probe" }))
        .await;
    wasm().await?.remove("probe").await.unwrap();
    assert!(kit().await?.list().await?.is_empty());

    Ok(())
}

#[laravel::test(app = create)]
async fn the_sandbox_holds_misbehaving_plugins(_app: Application) -> laravel::Result<()> {
    wasm().await?.upload(support::probe()).await.unwrap();
    kit().await?.install("probe").await.unwrap();

    assert_eq!(
        misbehave("loop").await?.as_deref(),
        Some("The plugin took too long and was stopped.")
    );
    assert!(misbehave("grow").await?.unwrap().starts_with("The plugin stopped"));
    assert!(
        misbehave("forbidden")
            .await?
            .unwrap()
            .contains("isn't allowed to use `secrets.read`")
    );
    assert_eq!(misbehave("fail").await?.as_deref(), Some("Asked to fail."));

    // After all that, it still runs.
    assert_eq!(
        misbehave("nothing").await?.as_deref(),
        Some("Unknown misbehaviour `nothing`.")
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn plugins_reach_only_the_hosts_they_name(app: Application) -> laravel::Result<()> {
    let http = client::fake().with("api.example.com/ping", "pong");
    wasm().await?.upload(support::probe()).await.unwrap();
    kit().await?.install("probe").await.unwrap();

    let error = misbehave("fetch").await?.unwrap();
    assert!(
        error.contains("isn't allowed to reach `elsewhere.example.org`"),
        "{error}"
    );
    app.assert_database_has(
        "wasm_plugin_data",
        json!({ "plugin": "probe", "key": "fetched", "value": "200 pong" }),
    )
    .await;
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = create_bare)]
async fn uploads_must_fit_what_the_application_offers(_app: Application) -> laravel::Result<()> {
    let host = wasm().await?;

    assert!(matches!(
        host.upload(b"not a plugin".to_vec()).await,
        Err(WasmError::NotAComponent(_))
    ));
    assert!(matches!(
        host.inspect(&support::probe()).await,
        Err(WasmError::UnknownCapability(capability)) if capability == "notes.add"
    ));
    assert!(kit().await?.list().await?.is_empty());

    Ok(())
}

#[laravel::test(app = create_with_squatter)]
async fn an_upload_cannot_take_a_compiled_plugins_key(_app: Application) -> laravel::Result<()> {
    assert!(matches!(wasm().await?.upload(support::probe()).await, Err(WasmError::KeyTaken(key)) if key == "probe"));
    assert!(matches!(
        wasm().await?.remove("probe").await,
        Err(WasmError::Unknown(_))
    ));

    Ok(())
}
