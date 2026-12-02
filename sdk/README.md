# LavaCrab Plugin SDK

Write plugins for applications built with [LavaCrab PluginKit](../README.md), in Rust, compiled to a WebAssembly component that administrators upload.

## Getting started

```sh
rustup target add wasm32-wasip2
cargo new --lib my-plugin
```

```toml
# Cargo.toml
[lib]
crate-type = ["cdylib"]

[dependencies]
lavacrab-plugin-sdk = "0.1"
serde_json = "1"
```

```rust
// src/lib.rs
use lavacrab_plugin_sdk::{Event, Manifest, Plugin, Setting, http, log, settings};
use serde_json::json;

struct SlackNotify;

impl Plugin for SlackNotify {
    fn manifest() -> Manifest {
        Manifest::new("slack-notify", "Slack notifications", env!("CARGO_PKG_VERSION"), "Posts new issues to a Slack channel.")
            .author("Acme")
            .setting(Setting::url("webhook", "Webhook address").required())
            .capability("http:hooks.slack.com")
            .event("issue.created")
    }

    fn on_event(event: Event) -> Result<(), String> {
        let issue: serde_json::Value = event.json()?;
        let text = format!("New issue: {}", issue["title"].as_str().unwrap_or("untitled"));
        let reply = http::post_json(&settings::text("webhook"), &json!({ "text": text }))?;
        if reply.status >= 400 {
            log::warn(format!("Slack answered {}", reply.status));
        }
        Ok(())
    }
}

lavacrab_plugin_sdk::plugin!(SlackNotify);
```

```sh
cargo build --release --target wasm32-wasip2
# upload target/wasm32-wasip2/release/my_plugin.wasm
```

## What a plugin can do

| Module | What it does | Capability |
| --- | --- | --- |
| `settings` | Read what the administrator set | — |
| `log` | Write to the application's log | — |
| `storage` | Keep data between calls, as text or JSON | `storage` |
| `http` | Send requests | `http:<host>` |
| `actions` | Ask the application to do something it offers | the action's name |

Implement any of `installed`, `uninstalling`, `on_event` and `share` on `Plugin`; the rest do nothing.

Every call starts the plugin afresh, so statics and memory don't carry over: keep what must last in `storage`. Calls are limited in time and memory by the application.

Which events and actions exist is up to each application; its documentation lists them. An upload asking for one the application doesn't offer is refused with a message that names it.

## Other languages

The SDK wraps the contract in [`wit/plugin.wit`](wit/plugin.wit). Plugins in other languages implement the same world with their own component tooling, such as `componentize-py`, `jco componentize` or TinyGo, and pass settings as JSON in PluginKit's setting format.

## License

MIT
