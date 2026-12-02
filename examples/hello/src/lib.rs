//! The smallest useful plugin: a greeting every page can show, set by an administrator.
//!
//! ```sh
//! cargo build --release --target wasm32-wasip2 -p lavacrab-plugin-hello
//! # then upload target/wasm32-wasip2/release/lavacrab_plugin_hello.wasm
//! ```

use std::time::{SystemTime, UNIX_EPOCH};

use lavacrab_plugin_sdk::{Manifest, Plugin, Setting, log, settings, storage};
use serde_json::{Value, json};

struct Hello;

impl Plugin for Hello {
    fn manifest() -> Manifest {
        Manifest::new(
            "hello",
            "Hello",
            env!("CARGO_PKG_VERSION"),
            "Greets everyone on every page, in words you choose.",
        )
        .author("LavaCrab PluginKit")
        .setting(
            Setting::text("greeting", "Greeting")
                .default("Hello from WebAssembly!")
                .required()
                .max_length(120),
        )
        .capability("storage")
    }

    fn installed() -> Result<(), String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?;
        log::info("Hello is installed.");
        storage::set_json("installed_at", &now.as_secs())
    }

    fn share() -> Result<Option<Value>, String> {
        Ok(Some(json!({
            "greeting": settings::text("greeting"),
            "installed_at": storage::get_json::<u64>("installed_at"),
        })))
    }
}

lavacrab_plugin_sdk::plugin!(Hello);
