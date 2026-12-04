# LavaCrab PluginKit

[![CI](https://github.com/zv-lab/lavacrab-pluginkit/actions/workflows/ci.yml/badge.svg)](https://github.com/zv-lab/lavacrab-pluginkit/actions/workflows/ci.yml)
[![Laravel for Rust](https://img.shields.io/badge/laravel%2Frust--framework-0.2-FF2D20?logo=laravel&logoColor=white)](https://github.com/laravel/rust-framework)

Runtime plugins for [Laravel for Rust](https://github.com/laravel/rust-framework) applications. Administrators install, turn on and off, configure and uninstall them without a deploy.

A plugin is a Rust type compiled into your application, or a WebAssembly component uploaded while it runs. PluginKit keeps which plugins are installed, which are on, and their settings in a `plugins` table. Installing runs the plugin's `installed` hook and rolls back if it fails; uninstalling runs `uninstalling` and forgets the settings. A plugin can require others, and PluginKit keeps them on while it is.

## Installation

```toml
[dependencies]
lavacrab-pluginkit = { version = "0.2", features = ["postgres"] }
```

Pick the feature for your database: `postgres`, `mysql` or `sqlite`. Then register PluginKit as a service provider; it adds the `plugins` table to your migrations:

```rust
use lavacrab_pluginkit::PluginKit;

Application::configure().with_providers(|providers| {
    providers.add(PluginKit::new().plugin(Announcements).plugin(Changelog));
});
```

## Writing a plugin

```rust
use lavacrab_pluginkit::{Plugin, Setting, Settings, async_trait};
use serde_json::{Value, json};

pub struct Announcements;

#[async_trait]
impl Plugin for Announcements {
    fn key(&self) -> &'static str { "announcements" }
    fn name(&self) -> &'static str { "Announcements" }
    fn description(&self) -> &'static str { "Show a banner on every page." }
    fn version(&self) -> &'static str { "1.0.0" }

    fn settings(&self) -> Vec<Setting> {
        vec![
            Setting::textarea("message", "Message").required().max_length(280),
            Setting::select("tone", "Tone", &[("info", "Information"), ("warning", "Warning")]),
            Setting::datetime("ends_at", "Show until"),
        ]
    }

    async fn share(&self, settings: &Settings) -> laravel::Result<Option<Value>> {
        Ok(Some(json!({ "message": settings.text("message"), "tone": settings.text("tone") })))
    }
}
```

Only the four names are required. The rest are optional:

| Method | Purpose |
| --- | --- |
| `author`, `url` | Shown on the plugin's card |
| `requires` | Keys of plugins that must be on |
| `permissions` | What it may do, for review before installing |
| `settings` | Its settings form: `text`, `textarea`, `url`, `toggle`, `select`, `datetime` |
| `register` | Routes, commands or migrations, added at boot. They exist while the plugin is off, so check `lavacrab_pluginkit::enabled(key)` |
| `installed`, `uninstalling` | One-off work, such as seeding or cleaning up data |
| `share` | Data for every page while the plugin is on, such as Inertia shared props |

## Managing plugins

```rust
let kit = laravel::resolve::<PluginKit>().await?;

kit.list().await?;                       // status, settings and dependencies
kit.install("announcements").await?;     // Err(Problem) says why not
kit.configure("announcements", &input).await?;
kit.disable("announcements").await?;
kit.shared().await?;                     // { "announcements": { ... } }
```

A refused action returns a `Problem`: `Unknown`, `NotInstalled`, `AlreadyInstalled`, `Requires`, `NeededBy`, `Invalid` (errors per setting) or `Failed`. The same actions are available as `plugin:list`, `plugin:install`, `plugin:enable`, `plugin:disable` and `plugin:uninstall`.

## Plugins added at runtime

A `PluginSource` supplies plugins that can change while the application runs, and PluginKit manages them like listed ones:

```rust
PluginKit::new().plugin(Announcements).source(my_source)
```

[`lavacrab-pluginkit-wasm`](wasm/README.md) is such a source: administrators upload WebAssembly components that run in a sandbox with only the permissions they approved. Write them in Rust with [`lavacrab-plugin-sdk`](sdk/README.md), or in any language that targets the [`lavacrab:plugin`](wasm/wit/plugin.wit) world.

| Crate | |
| --- | --- |
| [`lavacrab-pluginkit`](.) | Plugins, their lifecycle and settings |
| [`lavacrab-pluginkit-wasm`](wasm) | Sandboxed WebAssembly plugins |
| [`lavacrab-plugin-sdk`](sdk) | Writing WebAssembly plugins in Rust |
| [`examples/hello`](examples/hello) | A minimal SDK plugin |

## Testing

The tests need PostgreSQL and the `wasm32-wasip2` target:

```sh
rustup target add wasm32-wasip2
PLUGINKIT_TEST_DATABASE_URL=postgres://postgres:password@127.0.0.1:5432/pluginkit_test cargo test --features postgres
```

## License

[MIT](LICENSE.md)
