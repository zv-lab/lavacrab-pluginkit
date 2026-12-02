# LavaCrab PluginKit — WebAssembly

Plugins that administrators **upload** to a running [Laravel for Rust](https://github.com/laravel/rust-framework) application, without a build or a deploy. Each plugin is a WebAssembly component that runs in a sandbox: it reaches nothing outside it except what it asks for in its manifest and an administrator approves when installing it.

Uploaded plugins join [LavaCrab PluginKit](../README.md) as a plugin source, so they are installed, turned on and off, configured and uninstalled exactly like compiled ones, on the same pages.

Plugins can be written in any language that builds [WebAssembly components](https://component-model.bytecodealliance.org/): Rust with [`lavacrab-plugin-sdk`](../sdk/README.md), or JavaScript, Python, Go, C and others from the contract in [`wit/plugin.wit`](wit/plugin.wit).

## Installation

```toml
[dependencies]
lavacrab-pluginkit = { version = "0.1", features = ["postgres"] }
lavacrab-pluginkit-wasm = { version = "0.1", features = ["postgres"] }
```

Add a `WasmHost` to PluginKit as a source. It adds two tables to your migrations: `wasm_plugins`, which keeps each upload so every server can load it, and `wasm_plugin_data`, the plugins' own storage.

```rust
use lavacrab_pluginkit::PluginKit;
use lavacrab_pluginkit_wasm::WasmHost;

let wasm = WasmHost::new()
    .event("issue.created", "When someone reports an issue")
    .action("issues.comment", "Comment on issues", |call| async move {
        let issue = call.payload["issue"].as_i64().ok_or("Which issue?")?;
        let body = call.payload["body"].as_str().unwrap_or_default();
        comment_as_plugin(&call.plugin, issue, body).await.map_err(|error| error.to_string())?;
        Ok(serde_json::json!({ "ok": true }))
    });

Application::configure().with_providers(|providers| {
    providers.add(PluginKit::new().plugin(Announcements).source(wasm));
});
```

## What the application offers

The host knows nothing about your application. You describe what plugins may use:

- **Events** with `event(name, description)`: things that happen, which plugins can listen for. Send one with `emit`, and every plugin that is on and listens for it gets its JSON payload:

  ```rust
  let wasm = laravel::resolve::<WasmHost>().await?;
  wasm.emit("issue.created", &issue).await?;
  ```

  `is_heard(event)` says whether any plugin that is on listens for it, to skip the work of preparing or queueing an event nobody wants.

  Plugins run within the caller's request, one after another. Emit from a queued job when the person who caused the event shouldn't wait. `emit` reports how each plugin did; one that fails is logged and doesn't stop the rest.

- **Actions** with `action(name, description, handler)`: things plugins may ask the application to do, with a JSON payload and a JSON answer. The handler learns which plugin is asking.

Two capabilities are built in:

- `storage`: a small key-value store of the plugin's own, emptied when it is uninstalled,
- `http:<host>`: requests to `host`, `*.domain` for its subdomains, or `*` for anywhere on the internet. Requests go through Laravel's HTTP client, so `client::fake()` covers them in tests.

  Plugins never reach the server's own networks, whatever host they name: loopback, private ranges, link-local addresses such as cloud metadata services, and carrier-grade NAT are refused, checked as names are resolved for the connection so a second lookup can't swap in another address. Redirects come back to the plugin as they are instead of being followed. An application whose plugins must reach internal services opts in with `WasmHost::allow_private_network()`.

The descriptions you give are what an administrator reads before installing a plugin: `PluginInfo::permissions` lists each capability and event the plugin uses, in words.

## Uploading

```rust
let manifest = wasm.inspect(&bytes).await?;   // check it and show what it asks for, saving nothing
let manifest = wasm.upload(bytes).await?;     // save it; it's now available to install
wasm.remove("slack-notify").await?;           // delete an uninstalled upload and its data
```

An upload is compiled, linked and asked for its manifest. It is refused, with a `WasmError` that says why, when it isn't a component for this contract, imports anything the host doesn't offer, asks for a capability or event the application doesn't offer, or takes the key of a compiled plugin. Uploading a plugin with the key of an earlier upload replaces it and keeps its installation and settings.

## The sandbox

Every call runs in a fresh instance with:

- no files, environment variables, arguments or sockets; clocks and randomness only,
- nothing kept in memory from earlier calls,
- a memory limit (32 MiB) and a time limit (2 seconds), after which the call is stopped,
- only the host functions its capabilities allow.

```rust
WasmHost::new().limits(
    Limits::default()
        .memory(64 * 1024 * 1024)
        .timeout(Duration::from_secs(5))
        .upload(20 * 1024 * 1024)
        .share_for(Duration::from_secs(30)),
)
```

`wasm.sandbox()` returns the limits in force, which serialize to JSON for a page that tells administrators about them.

What a plugin shares with every page is reused for `share_for` (a minute) while its settings stay the same, so pages don't wait on plugins. A plugin that fails while sharing shares nothing rather than breaking the page.

## Performance

Measured with the test plugin (258 KiB) in a release build:

| Step | Time |
| --- | --- |
| Compile and describe an upload, once per process | ~23 ms |
| An event in a fresh sandbox, without I/O | ~60 µs |
| An event that reads and writes storage twice and calls an action | ~3 ms, nearly all database |
| Shared data, reused | ~2 µs |

Run the benchmark yourself:

```sh
cargo test -p lavacrab-pluginkit-wasm --release --features postgres --test benchmark -- --ignored --nocapture
```

## The contract

[`wit/plugin.wit`](wit/plugin.wit) is the `lavacrab:plugin@0.1.0` package. A plugin exports `guest`, which describes it and handles its hooks and events, and imports `host`. Payloads are JSON strings, so the contract stays the same while applications add events and actions of their own.

The contract follows semantic versioning: additions keep the version's major number, and a change that breaks plugins starts a new major version, which a host will support alongside the old one for a while.

## Security notes

- The sandbox protects the server; capabilities protect the data. A plugin allowed `http:hooks.slack.com` can send it anything the plugin can see, so read the permissions before installing.
- A plugin can only reach the hosts it names. `http:*` lets it reach anywhere on the internet, and says so to the administrator; it still can't reach your own network unless the host allows it.
- Uploading is an administrator's task: protect the page that calls `upload` as you would any other administration page.

## License

MIT
