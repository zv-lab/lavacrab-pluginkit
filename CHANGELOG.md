# Changelog

## 0.2.0 (2026-12-04)

- `lavacrab-pluginkit` and `lavacrab-pluginkit-wasm` require `laravel-rust` 0.2. `lavacrab-plugin-sdk` is unchanged and stays at 0.1.

## 0.1.0 (2026-12-04)

- First release: the `Plugin` trait with settings, dependencies and lifecycle hooks, `PluginKit` to install, turn on and off, configure and uninstall plugins at runtime, a `plugins` table, settings validated against each plugin's schema, shared data for every page, `plugin:*` console commands, `PluginSource` for plugins that come and go while the application runs, settings forms read from JSON, `datetime` settings kept in UTC, and permissions to review before installing. Alongside: `lavacrab-pluginkit-wasm`, which runs uploaded WebAssembly plugins in a sandbox with capabilities, time and memory limits it reports through `WasmHost::sandbox`, and `lavacrab-plugin-sdk`, for writing them in Rust against the `lavacrab:plugin@0.1.0` contract.
