# LavaCrab PluginKit

Plugins that administrators install, turn on and off, configure and uninstall at runtime, for [Laravel for Rust](https://github.com/laravel/rust-framework) applications.

A plugin is a Rust type compiled into your application, or a WebAssembly component an administrator uploads while it runs (see [WebAssembly plugins](#webassembly-plugins)). PluginKit keeps which plugins are installed, whether each is on, and their settings in a `plugins` table, so an administrator can manage them without a deploy:

- **install** a plugin, which records its version, runs its `installed` hook and turns it on; a failing hook leaves nothing behind,
- **turn it off and on** again, keeping its settings,
- **configure** it through a form built from the settings it declares, checked before they are saved,
- **uninstall** it, which runs its `uninstalling` hook and forgets its settings.

Plugins may need other plugins: one can't be installed or turned on before the plugins it needs, and those can't be turned off while it is on.

## Installation

```toml
[dependencies]
lavacrab-pluginkit = { version = "0.1", features = ["postgres"] }
```

Enable the feature for your database: `postgres`, `mysql` or `sqlite`.

Register PluginKit with your plugins as a service provider. It adds the `plugins` table to your migrations:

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
            Setting::url("link", "Link"),
            Setting::toggle("dismissible", "Let people close it").default(true),
        ]
    }

    async fn share(&self, settings: &Settings) -> laravel::Result<Option<Value>> {
        Ok(Some(json!({ "message": settings.text("message"), "tone": settings.text("tone") })))
    }
}
```

Every hook is optional except the four names:

| Method | What it's for |
| --- | --- |
| `author`, `url` | Shown on the plugin's card |
| `requires` | Keys of the plugins it needs on |
| `permissions` | What it may do, for an administrator to review before installing it |
| `source` | Where it comes from: `bundled` unless changed, `wasm` for uploaded plugins |
| `settings` | The fields of its settings form: `text`, `textarea`, `url`, `toggle`, `select` and `datetime`, with `help`, `default`, `required` and `max_length` |
| `register` | Routes, commands or migrations, added at boot like a service provider's; check `lavacrab_pluginkit::enabled(key)` in them, since they exist while the plugin is off |
| `installed`, `uninstalling` | Work to do once, such as seeding data or cleaning it up |
| `share` | Data for every page while the plugin is on, such as Inertia shared props |

## Plugins from a source

Plugins can also come and go while the application runs. A `PluginSource` hands PluginKit its current plugins whenever it asks; PluginKit manages them exactly like listed ones:

```rust
PluginKit::new().plugin(Announcements).source(my_source)
```

A plugin from a source returns owned text from `key`, `name` and the rest, and may read its settings form from JSON, since `Setting` deserializes from `{"key": "...", "label": "...", "kind": "text"}`. A source plugin whose key is already taken is left out.

## WebAssembly plugins

[`lavacrab-pluginkit-wasm`](wasm/README.md) is a source of plugins compiled to WebAssembly components, uploaded by administrators and run in a sandbox. They can be written in Rust with [`lavacrab-plugin-sdk`](sdk/README.md), or in any language that builds components for the [`lavacrab:plugin` world](wasm/wit/plugin.wit).

## Managing plugins

Resolve `PluginKit` from the container in your handlers:

```rust
let kit = laravel::resolve::<PluginKit>().await?;

kit.list().await?;                       // every plugin with its status, settings and dependencies
kit.install("announcements").await?;     // Err(Problem) says why not
kit.configure("announcements", &input).await?;
kit.disable("announcements").await?;
kit.shared().await?;                     // { "announcements": { ... } } for the plugins that are on
```

Each action returns a `Problem` when it can't be done: `Unknown`, `NotInstalled`, `AlreadyInstalled`, `Requires(keys)`, `NeededBy(keys)`, `Invalid(errors by setting)` or `Failed(error)`. Validation messages are plain English, ready to be passed through your translations.

The same actions are console commands: `plugin:list`, `plugin:install`, `plugin:enable`, `plugin:disable` and `plugin:uninstall`.

Plugin states are cached for a few seconds and refreshed after every change, so checking them on each request is cheap.

## Repository

| Crate | What it is |
| --- | --- |
| [`lavacrab-pluginkit`](.) | Plugins, their lifecycle and settings |
| [`lavacrab-pluginkit-wasm`](wasm) | Uploaded WebAssembly plugins, sandboxed |
| [`lavacrab-plugin-sdk`](sdk) | Writing WebAssembly plugins in Rust |
| [`examples/hello`](examples/hello) | A small plugin built with the SDK |

## Testing

The tests run against PostgreSQL. Point `PLUGINKIT_TEST_DATABASE_URL` at a database they may copy. The WebAssembly tests build a plugin, so they need the `wasm32-wasip2` target:

```sh
rustup target add wasm32-wasip2
PLUGINKIT_TEST_DATABASE_URL=postgres://postgres:password@127.0.0.1:5432/pluginkit_test cargo test --features postgres
```

## License

MIT
