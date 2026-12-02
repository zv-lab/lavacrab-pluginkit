use std::collections::HashSet;

use lavacrab_pluginkit::Setting;
use serde::{Deserialize, Serialize};

use crate::bindings::exports::lavacrab::plugin::guest;
use crate::{Catalog, WasmError};

/// What a WebAssembly plugin says about itself, checked against what the application offers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub key: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: Option<String>,
    pub url: Option<String>,
    pub requires: Vec<String>,
    pub settings: Vec<Setting>,
    pub capabilities: Vec<String>,
    pub events: Vec<String>,
}

/// What a capability lets a plugin do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Capability {
    Storage,
    /// Requests to a host: `example.com`, `*.example.com` for its subdomains, or `*` for any.
    Http(String),
    /// An action the application offers, by name.
    Action(String),
}

impl Capability {
    fn parse(text: &str) -> Self {
        match text.strip_prefix("http:") {
            Some(host) => Self::Http(host.to_owned()),
            None if text == "storage" => Self::Storage,
            None => Self::Action(text.to_owned()),
        }
    }

    /// Whether this capability lets a plugin send requests to `host`.
    pub(crate) fn allows_host(&self, host: &str) -> bool {
        let Self::Http(pattern) = self else {
            return false;
        };
        let host = host.to_ascii_lowercase();
        match pattern.strip_prefix("*.") {
            _ if pattern == "*" => true,
            Some(domain) => host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.')),
            None => host == *pattern,
        }
    }
}

impl Manifest {
    /// Reads the manifest a plugin returned, refusing anything malformed or anything the
    /// application doesn't offer.
    pub(crate) fn read(raw: guest::Manifest, catalog: &Catalog) -> Result<Self, WasmError> {
        let invalid = |message: String| WasmError::Manifest(message);

        let key_is_valid = !raw.key.is_empty()
            && raw.key.len() <= 64
            && raw
                .key
                .starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && raw
                .key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !key_is_valid {
            return Err(invalid(format!(
                "The key `{}` should be lowercase letters, digits and dashes.",
                raw.key
            )));
        }
        for (field, value, max) in [
            ("name", &raw.name, 80),
            ("version", &raw.version, 32),
            ("description", &raw.description, 500),
        ] {
            if value.trim().is_empty() || value.chars().count() > max {
                return Err(invalid(format!(
                    "The {field} should be between 1 and {max} characters."
                )));
            }
        }

        let settings: Vec<Setting> = serde_json::from_str(if raw.settings.trim().is_empty() {
            "[]"
        } else {
            &raw.settings
        })
        .map_err(|error| invalid(format!("The settings aren't valid: {error}.")))?;
        let mut seen = HashSet::new();
        if let Some(setting) = settings.iter().find(|setting| !seen.insert(setting.key())) {
            return Err(invalid(format!("Two settings share the key `{}`.", setting.key())));
        }

        for capability in &raw.capabilities {
            let known = match Capability::parse(capability) {
                Capability::Storage => true,
                Capability::Http(host) => is_host_pattern(&host),
                Capability::Action(name) => catalog.actions.contains_key(&name),
            };
            if !known {
                return Err(WasmError::UnknownCapability(capability.clone()));
            }
        }
        if let Some(event) = raw.events.iter().find(|event| !catalog.events.contains_key(*event)) {
            return Err(WasmError::UnknownEvent(event.clone()));
        }

        Ok(Self {
            key: raw.key,
            name: raw.name,
            version: raw.version,
            description: raw.description,
            author: raw.author.filter(|author| !author.trim().is_empty()),
            url: raw
                .url
                .filter(|url| url.starts_with("https://") || url.starts_with("http://")),
            requires: raw.requires,
            settings,
            capabilities: raw.capabilities,
            events: raw.events,
        })
    }

    pub(crate) fn capabilities(&self) -> impl Iterator<Item = Capability> + '_ {
        self.capabilities.iter().map(|capability| Capability::parse(capability))
    }

    pub(crate) fn may(&self, wanted: &Capability) -> bool {
        self.capabilities().any(|capability| capability == *wanted)
    }
}

fn is_host_pattern(pattern: &str) -> bool {
    let host = pattern.strip_prefix("*.").unwrap_or(pattern);
    pattern == "*"
        || (!host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == ':'))
}

#[cfg(test)]
mod tests {
    use super::Capability;

    #[test]
    fn http_capabilities_match_their_hosts() {
        let exact = Capability::Http("hooks.slack.com".into());
        assert!(exact.allows_host("hooks.slack.com"));
        assert!(exact.allows_host("Hooks.Slack.com"));
        assert!(!exact.allows_host("evil-hooks.slack.com"));

        let subdomains = Capability::Http("*.example.com".into());
        assert!(subdomains.allows_host("api.example.com"));
        assert!(!subdomains.allows_host("example.com"));
        assert!(!subdomains.allows_host("badexample.com"));

        assert!(Capability::Http("*".into()).allows_host("anything.test"));
        assert!(!Capability::Storage.allows_host("example.com"));
    }
}
