//! A plugin that exercises everything the host offers, and misbehaves on request, for the host's tests.

use lavacrab_plugin_sdk::{Event, Manifest, Plugin, Setting, actions, http, settings, storage};
use serde_json::{Value, json};

struct Probe;

impl Plugin for Probe {
    fn manifest() -> Manifest {
        Manifest::new(
            "probe",
            "Probe",
            env!("CARGO_PKG_VERSION"),
            "Tries everything the host offers.",
        )
        .author("PluginKit tests")
        .setting(Setting::text("greeting", "Greeting").default("Hello").required())
        .setting(Setting::select("tone", "Tone", &[("calm", "Calm"), ("loud", "Loud")]))
        .capability("storage")
        .capability("notes.add")
        .capability("http:api.example.com")
        .event("thing.happened")
        .event("misbehave")
    }

    fn installed() -> Result<(), String> {
        storage::set("installed", "yes")
    }

    fn on_event(event: Event) -> Result<(), String> {
        let payload: Value = event.json()?;
        if event.is("thing.happened") {
            let count = storage::get_json::<u64>("count").unwrap_or(0) + 1;
            storage::set_json("count", &count)?;
            let text = format!(
                "{} {}",
                settings::text("greeting"),
                payload["name"].as_str().unwrap_or("?")
            );
            actions::call("notes.add", &json!({ "text": text }))?;
            return Ok(());
        }

        match payload["how"].as_str().unwrap_or_default() {
            "loop" => loop {
                std::hint::black_box(());
            },
            "grow" => {
                let mut hoard: Vec<Vec<u8>> = Vec::new();
                loop {
                    hoard.push(vec![1; 1024 * 1024]);
                    std::hint::black_box(&hoard);
                }
            }
            "forbidden" => actions::call("secrets.read", &json!({})).map(drop),
            "fetch" => {
                let reply = http::get("https://api.example.com/ping")?;
                storage::set("fetched", &format!("{} {}", reply.status, reply.body))?;
                http::get("https://elsewhere.example.org/").map(drop)
            }
            "fail" => Err("Asked to fail.".to_owned()),
            other => Err(format!("Unknown misbehaviour `{other}`.")),
        }
    }

    fn share() -> Result<Option<Value>, String> {
        Ok(Some(json!({
            "greeting": settings::text("greeting"),
            "count": storage::get_json::<u64>("count").unwrap_or(0),
        })))
    }
}

lavacrab_plugin_sdk::plugin!(Probe);
