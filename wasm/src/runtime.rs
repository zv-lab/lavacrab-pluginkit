use std::sync::Arc;
use std::time::Duration;

use lavacrab_pluginkit::Settings;
use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Config, Engine, Store, StoreLimitsBuilder, Trap};

use crate::bindings::{self, PluginPre};
use crate::manifest::Manifest;
use crate::state::State;
use crate::{Catalog, Limits};

/// How often the engine's clock ticks, which bounds how precisely a call's time limit is kept.
const TICK: Duration = Duration::from_millis(10);

/// The compiler and the functions every plugin is linked against, shared by all plugins.
pub(crate) struct Runtime {
    engine: Engine,
    linker: Linker<State>,
}

impl Runtime {
    pub(crate) fn new() -> wasmtime::Result<Self> {
        let mut config = Config::new();
        // A plugin that loops forever is stopped once its call's ticks run out.
        config.epoch_interruption(true);
        let engine = Engine::new(&config)?;

        let mut linker = Linker::new(&engine);
        wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
        bindings::lavacrab::plugin::host::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;

        let clock = engine.weak();
        std::thread::Builder::new()
            .name("pluginkit-wasm-clock".into())
            .spawn(move || {
                while let Some(engine) = clock.upgrade() {
                    engine.increment_epoch();
                    drop(engine);
                    std::thread::sleep(TICK);
                }
            })?;

        Ok(Self { engine, linker })
    }

    /// Compiles a component and links it, which fails when it needs something the host doesn't offer.
    pub(crate) fn prepare(&self, module: &[u8]) -> wasmtime::Result<PluginPre<State>> {
        let component = Component::new(&self.engine, module)?;
        PluginPre::new(self.linker.instantiate_pre(&component)?)
    }

    /// A fresh sandbox running the plugin, with nothing left from earlier calls.
    pub(crate) async fn start(
        &self,
        pre: &PluginPre<State>,
        manifest: Arc<Manifest>,
        settings: Settings,
        catalog: Arc<Catalog>,
        limits: &Limits,
    ) -> wasmtime::Result<(Store<State>, bindings::Plugin)> {
        let store_limits = StoreLimitsBuilder::new()
            .memory_size(limits.memory)
            .instances(16)
            .build();
        let mut store = Store::new(&self.engine, State::new(manifest, settings, catalog, store_limits));
        store.limiter(|state| &mut state.limits);
        store.set_epoch_deadline(ticks(limits.timeout));
        store.epoch_deadline_trap();

        let plugin = pre.instantiate_async(&mut store).await?;

        Ok((store, plugin))
    }
}

fn ticks(timeout: Duration) -> u64 {
    (timeout.as_millis() / TICK.as_millis()).max(1) as u64
}

/// Says why a call into a plugin failed, in words an administrator can act on.
pub(crate) fn explain(error: &wasmtime::Error) -> String {
    match error.downcast_ref::<Trap>() {
        Some(Trap::Interrupt) => "The plugin took too long and was stopped.".to_owned(),
        Some(trap) => format!("The plugin stopped: {trap}."),
        None => format!("The plugin couldn't run: {error:#}."),
    }
}
