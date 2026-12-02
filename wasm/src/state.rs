use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use laravel::http::client;
use laravel::http::client::reqwest::redirect::Policy;
use lavacrab_pluginkit::Settings;
use serde_json::Value;
use wasmtime::StoreLimits;
use wasmtime::component::ResourceTable;
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::bindings::lavacrab::plugin::host::{self, Header, Level, Request, Response};
use crate::manifest::{Capability, Manifest};
use crate::network::{self, PublicOnly};
use crate::{Call, Catalog, store};

/// The most a plugin may keep under one storage key, and read back from one response.
const MAX_VALUE: usize = 64 * 1024;
const MAX_RESPONSE: usize = 1024 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// What one call into a plugin can reach: its manifest, its settings and what the application offers.
pub(crate) struct State {
    pub(crate) limits: StoreLimits,
    wasi: WasiCtx,
    table: ResourceTable,
    manifest: Arc<Manifest>,
    settings: Settings,
    catalog: Arc<Catalog>,
}

impl State {
    pub(crate) fn new(manifest: Arc<Manifest>, settings: Settings, catalog: Arc<Catalog>, limits: StoreLimits) -> Self {
        // Nothing from the machine: no files, environment, arguments or sockets. Clocks and
        // randomness stay, since languages' standard libraries expect them.
        let wasi = WasiCtx::builder()
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false)
            .build();

        Self {
            limits,
            wasi,
            table: ResourceTable::new(),
            manifest,
            settings,
            catalog,
        }
    }

    fn require(&self, capability: &Capability, name: &str) -> Result<(), String> {
        if self.manifest.may(capability) {
            Ok(())
        } else {
            Err(format!(
                "The plugin isn't allowed to use `{name}`. Add it to the manifest's capabilities."
            ))
        }
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl host::Host for State {
    async fn log(&mut self, level: Level, message: String) {
        let plugin = &self.manifest.key;
        match level {
            Level::Debug => tracing::debug!(plugin, "{message}"),
            Level::Info => tracing::info!(plugin, "{message}"),
            Level::Warn => tracing::warn!(plugin, "{message}"),
            Level::Error => tracing::error!(plugin, "{message}"),
        }
    }

    async fn setting(&mut self, key: String) -> Option<String> {
        self.settings.get(&key).map(Value::to_string)
    }

    async fn call(&mut self, action: String, payload: String) -> Result<String, String> {
        self.require(&Capability::Action(action.clone()), &action)?;
        let entry = self
            .catalog
            .actions
            .get(&action)
            .ok_or_else(|| format!("The application has no action `{action}`."))?;
        let payload: Value =
            serde_json::from_str(&payload).map_err(|error| format!("The payload isn't valid JSON: {error}."))?;

        let answer = (entry.handler)(Call {
            plugin: self.manifest.key.clone(),
            payload,
        })
        .await?;

        Ok(answer.to_string())
    }

    async fn storage_get(&mut self, key: String) -> Option<String> {
        self.require(&Capability::Storage, "storage").ok()?;
        match store::data_get(&self.manifest.key, &key).await {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(plugin = self.manifest.key, "plugin storage failed: {error}");
                None
            }
        }
    }

    async fn storage_set(&mut self, key: String, value: String) -> Result<(), String> {
        self.require(&Capability::Storage, "storage")?;
        if key.is_empty() || key.len() > 191 {
            return Err("Storage keys should be between 1 and 191 bytes.".to_owned());
        }
        if value.len() > MAX_VALUE {
            return Err(format!("A stored value may be at most {MAX_VALUE} bytes."));
        }

        store::data_set(&self.manifest.key, &key, &value)
            .await
            .map_err(|error| error.to_string())
    }

    async fn storage_delete(&mut self, key: String) -> Result<(), String> {
        self.require(&Capability::Storage, "storage")?;

        store::data_delete(&self.manifest.key, &key)
            .await
            .map_err(|error| error.to_string())
    }

    async fn fetch(&mut self, request: Request) -> Result<Response, String> {
        let url =
            url::Url::parse(&request.url).map_err(|error| format!("`{}` isn't an address: {error}.", request.url))?;
        if !matches!(url.scheme(), "https" | "http") {
            return Err("Only http and https addresses can be fetched.".to_owned());
        }
        let host = url.host_str().unwrap_or_default();
        if !self
            .manifest
            .capabilities()
            .any(|capability| capability.allows_host(host))
        {
            return Err(format!(
                "The plugin isn't allowed to reach `{host}`. Add `http:{host}` to the manifest's capabilities."
            ));
        }
        let literal = match url.host() {
            Some(url::Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
            Some(url::Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
            _ => None,
        };
        let private_network = self.catalog.private_network;
        if !private_network && literal.is_some_and(network::is_internal) {
            return Err(format!("`{host}` is in a private network, which plugins can't reach."));
        }
        let method = request
            .method
            .to_ascii_uppercase()
            .parse()
            .map_err(|_| format!("`{}` isn't an HTTP method.", request.method))?;

        // Redirects come back to the plugin as they are: following one could lead to a host it may
        // not reach.
        let mut pending = client::request(method, url.as_str())
            .timeout(FETCH_TIMEOUT)
            .configure_transport(move |transport| {
                let transport = transport.redirect(Policy::none());
                if private_network {
                    transport
                } else {
                    transport.dns_resolver(Arc::new(PublicOnly))
                }
            });
        let mut content_type = "text/plain";
        for header in &request.headers {
            if header.name.eq_ignore_ascii_case("content-type") {
                content_type = &header.value;
            } else {
                pending = pending.header(&header.name, &header.value);
            }
        }
        if let Some(body) = request.body {
            pending = pending.body(body, content_type);
        }

        let response = pending.await.map_err(|error| error.to_string())?;
        if response.bytes().len() > MAX_RESPONSE {
            return Err(format!("The response is larger than {MAX_RESPONSE} bytes."));
        }

        Ok(Response {
            status: response.status().as_u16(),
            headers: response
                .headers()
                .iter()
                .filter_map(|(name, value)| {
                    Some(Header {
                        name: name.to_string(),
                        value: value.to_str().ok()?.to_owned(),
                    })
                })
                .collect(),
            body: response.text().into_owned(),
        })
    }
}
