mod support;

use std::sync::atomic::{AtomicBool, Ordering};

use laravel::container::Inject;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use lavacrab_pluginkit::{Plugin, PluginKit, Problem, Setting, Settings, Status, async_trait};
use serde_json::{Map, Value, json};

/// A plugin with one of each kind of setting, sharing its greeting while it is on.
struct Greeter;

#[async_trait]
impl Plugin for Greeter {
    fn key(&self) -> &'static str {
        "greeter"
    }

    fn name(&self) -> &'static str {
        "Greeter"
    }

    fn description(&self) -> &'static str {
        "Greets every visitor."
    }

    fn version(&self) -> &'static str {
        "1.2.0"
    }

    fn settings(&self) -> Vec<Setting> {
        vec![
            Setting::text("greeting", "Greeting")
                .default("Hello")
                .required()
                .max_length(10),
            Setting::select("tone", "Tone", &[("calm", "Calm"), ("loud", "Loud")]),
            Setting::url("link", "Link"),
            Setting::toggle("wave", "Wave").default(true),
            Setting::datetime("until", "Until"),
        ]
    }

    async fn share(&self, settings: &Settings) -> laravel::Result<Option<Value>> {
        Ok(Some(
            json!({ "greeting": settings.text("greeting"), "wave": settings.flag("wave") }),
        ))
    }
}

/// A plugin that needs the greeter on.
struct Echo;

#[async_trait]
impl Plugin for Echo {
    fn key(&self) -> &'static str {
        "echo"
    }

    fn name(&self) -> &'static str {
        "Echo"
    }

    fn description(&self) -> &'static str {
        "Repeats the greeting."
    }

    fn version(&self) -> &'static str {
        "0.1.0"
    }

    fn requires(&self) -> Vec<&str> {
        vec!["greeter"]
    }
}

/// A plugin whose installation fails, so it must leave nothing behind.
struct Broken;

static BROKEN_RAN: AtomicBool = AtomicBool::new(false);

#[async_trait]
impl Plugin for Broken {
    fn key(&self) -> &'static str {
        "broken"
    }

    fn name(&self) -> &'static str {
        "Broken"
    }

    fn description(&self) -> &'static str {
        "Fails to install."
    }

    fn version(&self) -> &'static str {
        "0.0.1"
    }

    async fn installed(&self, _settings: &Settings) -> laravel::Result<()> {
        BROKEN_RAN.store(true, Ordering::Relaxed);
        Err(laravel::Error::msg("the service is down"))
    }
}

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(PluginKit::new().plugin(Greeter).plugin(Echo).plugin(Broken));
        })
        .with_env("DB_CONNECTION", "postgres")
        .with_env("DATABASE_URL", support::test_database())
        .refresh_database()
}

fn create() -> Application {
    configure().create()
}

async fn kit() -> laravel::Result<Inject<PluginKit>> {
    laravel::resolve::<PluginKit>().await
}

fn input(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect()
}

#[laravel::test(app = create)]
async fn listed_plugins_start_available_with_their_defaults(_app: Application) -> laravel::Result<()> {
    let plugins = kit().await?.list().await?;

    assert_eq!(
        plugins.iter().map(|plugin| plugin.key.as_str()).collect::<Vec<_>>(),
        ["greeter", "echo", "broken"]
    );
    assert!(plugins.iter().all(|plugin| plugin.status == Status::Available));
    assert_eq!(plugins[0].values.text("greeting"), "Hello");
    assert_eq!(plugins[0].values.text("tone"), "calm");
    assert!(plugins[0].values.flag("wave"));
    assert_eq!(plugins[1].missing, ["greeter"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn installing_turns_a_plugin_on_and_uninstalling_forgets_it(app: Application) -> laravel::Result<()> {
    let kit = kit().await?;

    kit.install("greeter").await.unwrap();
    assert!(kit.is_enabled("greeter").await?);
    assert_eq!(
        kit.shared().await?["greeter"],
        json!({ "greeting": "Hello", "wave": true })
    );
    app.assert_database_has("plugins", json!({ "key": "greeter", "version": "1.2.0" }))
        .await;

    kit.configure("greeter", &input(&[("greeting", json!("Hi"))]))
        .await
        .unwrap();
    kit.disable("greeter").await.unwrap();
    assert!(!kit.is_enabled("greeter").await?);
    assert!(kit.shared().await?.is_empty());
    assert_eq!(kit.find("greeter").await.unwrap().status, Status::Disabled);

    // Turning it back on brings the settings it had.
    kit.enable("greeter").await.unwrap();
    assert_eq!(kit.settings("greeter").await?.unwrap().text("greeting"), "Hi");

    kit.uninstall("greeter").await.unwrap();
    app.assert_database_missing("plugins", json!({ "key": "greeter" }))
        .await;
    assert!(matches!(kit.disable("greeter").await, Err(Problem::NotInstalled)));
    kit.install("greeter").await.unwrap();
    assert_eq!(kit.settings("greeter").await?.unwrap().text("greeting"), "Hello");

    Ok(())
}

#[laravel::test(app = create)]
async fn plugins_wait_for_the_ones_they_need(_app: Application) -> laravel::Result<()> {
    let kit = kit().await?;

    assert!(matches!(kit.install("echo").await, Err(Problem::Requires(missing)) if missing == ["greeter"]));

    kit.install("greeter").await.unwrap();
    kit.install("echo").await.unwrap();
    assert!(matches!(kit.disable("greeter").await, Err(Problem::NeededBy(needed)) if needed == ["echo"]));
    assert!(matches!(kit.uninstall("greeter").await, Err(Problem::NeededBy(_))));
    assert_eq!(kit.find("greeter").await.unwrap().needed_by, ["echo"]);

    kit.disable("echo").await.unwrap();
    kit.disable("greeter").await.unwrap();
    assert!(matches!(kit.enable("echo").await, Err(Problem::Requires(_))));

    assert!(matches!(kit.install("missing").await, Err(Problem::Unknown(_))));
    assert!(matches!(kit.install("greeter").await, Err(Problem::AlreadyInstalled)));

    Ok(())
}

#[laravel::test(app = create)]
async fn settings_are_checked_before_they_are_saved(_app: Application) -> laravel::Result<()> {
    let kit = kit().await?;
    kit.install("greeter").await.unwrap();

    let refused = kit
        .configure(
            "greeter",
            &input(&[
                ("greeting", json!("   ")),
                ("tone", json!("angry")),
                ("link", json!("ftp://example.com")),
                ("until", json!("next tuesday")),
            ]),
        )
        .await;
    let Err(Problem::Invalid(errors)) = refused else {
        panic!("the settings should be refused");
    };
    assert_eq!(errors["greeting"], "Fill this in.");
    assert_eq!(errors["tone"], "Pick one of the options.");
    assert_eq!(errors["link"], "Enter an address that starts with https://.");
    assert_eq!(errors["until"], "Enter a date and time.");
    assert!(matches!(
        kit.configure("greeter", &input(&[("greeting", json!("Far too long a greeting"))])).await,
        Err(Problem::Invalid(errors)) if errors["greeting"] == "This is too long."
    ));

    // A form leaves an unticked box out, which turns the toggle off.
    let saved = kit
        .configure(
            "greeter",
            &input(&[
                ("greeting", json!(" Hey ")),
                ("tone", json!("loud")),
                ("link", json!("https://example.com")),
                ("until", json!("2026-12-24T19:00:00+07:00")),
                ("unknown", json!("ignored")),
            ]),
        )
        .await
        .unwrap();
    assert_eq!(saved.text("greeting"), "Hey");
    assert!(!saved.flag("wave"));
    // Moments are kept in UTC, whatever offset the form sent them with.
    assert_eq!(saved.text("until"), "2026-12-24T12:00:00Z");
    assert_eq!(saved.time("until"), Some("2026-12-24T12:00:00Z".parse()?));
    assert!(saved.get("unknown").is_none());
    assert_eq!(
        kit.shared().await?["greeter"],
        json!({ "greeting": "Hey", "wave": false })
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn a_failed_installation_leaves_nothing_behind(app: Application) -> laravel::Result<()> {
    let kit = kit().await?;

    assert!(matches!(kit.install("broken").await, Err(Problem::Failed(_))));
    assert!(BROKEN_RAN.load(Ordering::Relaxed));
    app.assert_database_missing("plugins", json!({ "key": "broken" })).await;
    assert_eq!(kit.find("broken").await.unwrap().status, Status::Available);

    Ok(())
}
