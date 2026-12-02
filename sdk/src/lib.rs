//! Write plugins for applications built with LavaCrab PluginKit, in Rust.
//!
//! A plugin is a WebAssembly component built for the `lavacrab:plugin` world. Implement
//! [`Plugin`], export it with [`plugin!`], and build it for `wasm32-wasip2`:
//!
//! ```ignore
//! use lavacrab_plugin_sdk::{Event, Manifest, Plugin, Setting, actions, settings};
//! use serde_json::json;
//!
//! struct Greeter;
//!
//! impl Plugin for Greeter {
//!     fn manifest() -> Manifest {
//!         Manifest::new("greeter", "Greeter", env!("CARGO_PKG_VERSION"), "Welcomes new issues.")
//!             .setting(Setting::text("greeting", "Greeting").default("Thanks for reporting!"))
//!             .event("issue.created")
//!             .capability("issues.comment")
//!     }
//!
//!     fn on_event(event: Event) -> Result<(), String> {
//!         let issue: serde_json::Value = event.json()?;
//!         actions::call("issues.comment", &json!({ "issue": issue["id"], "body": settings::text("greeting") }))?;
//!         Ok(())
//!     }
//! }
//!
//! lavacrab_plugin_sdk::plugin!(Greeter);
//! ```
//!
//! ```sh
//! cargo build --release --target wasm32-wasip2
//! ```
//!
//! The plugin keeps nothing in memory between calls: every call starts it afresh. Keep what
//! must last in [`storage`].

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

#[doc(hidden)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit",
        world: "plugin",
        pub_export_macro: true,
        export_macro_name: "__export_plugin_world",
        default_bindings_module: "lavacrab_plugin_sdk::bindings",
    });
}

#[doc(hidden)]
pub use bindings::exports::lavacrab::plugin::guest as __guest;

use bindings::lavacrab::plugin::host;

/// The WIT package this SDK builds plugins for.
pub const WIT_PACKAGE: &str = "lavacrab:plugin@0.1.0";

/// A plugin: what it is, and what it does when the application calls it. Every function but
/// [`manifest`](Plugin::manifest) does nothing unless implemented.
pub trait Plugin {
    /// What the plugin is and what it may do, shown to an administrator before installing it.
    fn manifest() -> Manifest;

    /// Runs once after the plugin is installed. An error undoes the installation.
    fn installed() -> Result<(), String> {
        Ok(())
    }

    /// Runs before the plugin is uninstalled. An error keeps it installed. Its storage is
    /// cleared afterwards.
    fn uninstalling() -> Result<(), String> {
        Ok(())
    }

    /// Handles an event the manifest listens for.
    fn on_event(_event: Event) -> Result<(), String> {
        Ok(())
    }

    /// What the application may show on every page while the plugin is on.
    fn share() -> Result<Option<Value>, String> {
        Ok(None)
    }
}

/// Exports a [`Plugin`] as the component's implementation of the `lavacrab:plugin` world.
#[macro_export]
macro_rules! plugin {
    ($plugin:ty) => {
        #[doc(hidden)]
        struct __LavacrabPlugin;

        impl $crate::__guest::Guest for __LavacrabPlugin {
            fn describe() -> $crate::__guest::Manifest {
                <$plugin as $crate::Plugin>::manifest().into_raw()
            }

            fn installed() -> ::core::result::Result<(), ::std::string::String> {
                <$plugin as $crate::Plugin>::installed()
            }

            fn uninstalling() -> ::core::result::Result<(), ::std::string::String> {
                <$plugin as $crate::Plugin>::uninstalling()
            }

            fn on_event(
                name: ::std::string::String,
                payload: ::std::string::String,
            ) -> ::core::result::Result<(), ::std::string::String> {
                <$plugin as $crate::Plugin>::on_event($crate::Event::new(name, payload))
            }

            fn share() -> ::core::result::Result<::core::option::Option<::std::string::String>, ::std::string::String> {
                <$plugin as $crate::Plugin>::share().map(|value| value.map(|value| value.to_string()))
            }
        }

        $crate::bindings::__export_plugin_world!(__LavacrabPlugin);
    };
}

/// What a plugin is and what it may do.
#[derive(Debug, Clone)]
pub struct Manifest {
    key: String,
    name: String,
    version: String,
    description: String,
    author: Option<String>,
    url: Option<String>,
    requires: Vec<String>,
    settings: Vec<Setting>,
    capabilities: Vec<String>,
    events: Vec<String>,
}

impl Manifest {
    /// `key` is a short, stable name such as `slack-notify`: lowercase letters, digits and dashes.
    pub fn new(
        key: impl Into<String>,
        name: impl Into<String>,
        version: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
            version: version.into(),
            description: description.into(),
            author: None,
            url: None,
            requires: Vec::new(),
            settings: Vec::new(),
            capabilities: Vec::new(),
            events: Vec::new(),
        }
    }

    pub fn author(mut self, author: impl Into<String>) -> Self {
        self.author = Some(author.into());
        self
    }

    /// Where to read more about the plugin.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Another plugin that must be on first.
    pub fn requires(mut self, key: impl Into<String>) -> Self {
        self.requires.push(key.into());
        self
    }

    /// A field on the plugin's settings form.
    pub fn setting(mut self, setting: Setting) -> Self {
        self.settings.push(setting);
        self
    }

    /// Something the plugin may do: `storage`, `http:<host>` (such as `http:hooks.slack.com` or
    /// `http:*.example.com`), or the name of an action the application offers.
    pub fn capability(mut self, capability: impl Into<String>) -> Self {
        self.capabilities.push(capability.into());
        self
    }

    /// An event the application sends that the plugin wants, such as `issue.created`.
    pub fn event(mut self, event: impl Into<String>) -> Self {
        self.events.push(event.into());
        self
    }

    #[doc(hidden)]
    pub fn into_raw(self) -> __guest::Manifest {
        __guest::Manifest {
            key: self.key,
            name: self.name,
            version: self.version,
            description: self.description,
            author: self.author,
            url: self.url,
            requires: self.requires,
            settings: Value::Array(self.settings.into_iter().map(|setting| setting.0).collect()).to_string(),
            capabilities: self.capabilities,
            events: self.events,
        }
    }
}

/// A field on a plugin's settings form, in LavaCrab PluginKit's setting format.
#[derive(Debug, Clone)]
pub struct Setting(Value);

impl Setting {
    fn new(kind: &str, key: &str, label: &str) -> Self {
        Self(json!({ "kind": kind, "key": key, "label": label }))
    }

    /// A line of text.
    pub fn text(key: &str, label: &str) -> Self {
        Self::new("text", key, label)
    }

    /// Text that may run over several lines.
    pub fn textarea(key: &str, label: &str) -> Self {
        Self::new("textarea", key, label)
    }

    /// A web address starting with `https://` or `http://`.
    pub fn url(key: &str, label: &str) -> Self {
        Self::new("url", key, label)
    }

    /// An on or off switch.
    pub fn toggle(key: &str, label: &str) -> Self {
        Self::new("toggle", key, label)
    }

    /// One of `options`, given as `(value, label)` pairs; the first is the default.
    pub fn select(key: &str, label: &str, options: &[(&str, &str)]) -> Self {
        let mut setting = Self::new("select", key, label);
        setting.0["options"] = options
            .iter()
            .map(|(value, label)| json!({ "value": value, "label": label }))
            .collect();
        setting
    }

    /// A date and time of day, kept as an RFC 3339 timestamp in UTC such as `2026-12-24T18:00:00Z`.
    pub fn datetime(key: &str, label: &str) -> Self {
        Self::new("datetime", key, label)
    }

    /// A hint under the field.
    pub fn help(mut self, help: &str) -> Self {
        self.0["help"] = help.into();
        self
    }

    /// The value before an administrator changes it.
    pub fn default(mut self, value: impl Into<Value>) -> Self {
        self.0["default"] = value.into();
        self
    }

    /// Refuses an empty value.
    pub fn required(mut self) -> Self {
        self.0["required"] = true.into();
        self
    }

    /// Refuses text longer than `max` characters.
    pub fn max_length(mut self, max: usize) -> Self {
        self.0["max"] = max.into();
        self
    }
}

/// An event from the application, with its JSON payload.
#[derive(Debug, Clone)]
pub struct Event {
    pub name: String,
    pub payload: String,
}

impl Event {
    #[doc(hidden)]
    pub fn new(name: String, payload: String) -> Self {
        Self { name, payload }
    }

    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }

    /// The payload read into `T`, or `serde_json::Value` for any JSON.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, String> {
        serde_json::from_str(&self.payload)
            .map_err(|error| format!("The `{}` payload is unexpected: {error}", self.name))
    }
}

/// The plugin's settings, as the administrator saved them, with defaults for the rest.
pub mod settings {
    use serde_json::Value;

    use super::host;

    pub fn get(key: &str) -> Option<Value> {
        host::setting(key).and_then(|json| serde_json::from_str(&json).ok())
    }

    /// A text setting, or an empty string.
    pub fn text(key: &str) -> String {
        match get(key) {
            Some(Value::String(text)) => text,
            _ => String::new(),
        }
    }

    /// A toggle, off when missing.
    pub fn flag(key: &str) -> bool {
        matches!(get(key), Some(Value::Bool(true)))
    }
}

/// Writes to the application's log, marked with the plugin's key.
pub mod log {
    use super::host::{self, Level};

    pub fn debug(message: impl AsRef<str>) {
        host::log(Level::Debug, message.as_ref());
    }

    pub fn info(message: impl AsRef<str>) {
        host::log(Level::Info, message.as_ref());
    }

    pub fn warn(message: impl AsRef<str>) {
        host::log(Level::Warn, message.as_ref());
    }

    pub fn error(message: impl AsRef<str>) {
        host::log(Level::Error, message.as_ref());
    }
}

/// The plugin's own storage, kept until it is uninstalled. Needs the `storage` capability.
pub mod storage {
    use serde::Serialize;
    use serde::de::DeserializeOwned;

    use super::host;

    pub fn get(key: &str) -> Option<String> {
        host::storage_get(key)
    }

    pub fn set(key: &str, value: &str) -> Result<(), String> {
        host::storage_set(key, value)
    }

    pub fn delete(key: &str) -> Result<(), String> {
        host::storage_delete(key)
    }

    /// A stored value read from JSON; none when missing or unreadable.
    pub fn get_json<T: DeserializeOwned>(key: &str) -> Option<T> {
        get(key).and_then(|json| serde_json::from_str(&json).ok())
    }

    pub fn set_json(key: &str, value: &impl Serialize) -> Result<(), String> {
        let json = serde_json::to_string(value).map_err(|error| error.to_string())?;
        set(key, &json)
    }
}

/// The actions the application offers. Each needs its name as a capability.
pub mod actions {
    use serde::Serialize;
    use serde_json::Value;

    use super::host;

    /// Calls an action with a JSON payload and returns its JSON answer.
    pub fn call(action: &str, payload: &impl Serialize) -> Result<Value, String> {
        let payload = serde_json::to_string(payload).map_err(|error| error.to_string())?;
        let answer = host::call(action, &payload)?;
        serde_json::from_str(&answer).map_err(|error| format!("`{action}` answered with invalid JSON: {error}"))
    }
}

/// HTTP requests. Each needs `http:<host>` for the address's host.
pub mod http {
    use serde::Serialize;

    pub use super::host::{Header, Request, Response};

    /// Sends a request as given.
    pub fn send(request: &Request) -> Result<Response, String> {
        super::host::fetch(request)
    }

    pub fn get(url: &str) -> Result<Response, String> {
        send(&Request {
            method: "GET".to_owned(),
            url: url.to_owned(),
            headers: Vec::new(),
            body: None,
        })
    }

    /// Posts `body` as JSON.
    pub fn post_json(url: &str, body: &impl Serialize) -> Result<Response, String> {
        send(&Request {
            method: "POST".to_owned(),
            url: url.to_owned(),
            headers: vec![Header {
                name: "content-type".to_owned(),
                value: "application/json".to_owned(),
            }],
            body: Some(serde_json::to_string(body).map_err(|error| error.to_string())?),
        })
    }
}
