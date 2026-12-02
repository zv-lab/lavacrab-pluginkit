//! Rough timings of the host's costs, printed rather than asserted:
//!
//! ```sh
//! cargo test -p lavacrab-pluginkit-wasm --release --features postgres --test benchmark -- --ignored --nocapture
//! ```

mod support;

use std::time::{Duration, Instant};

use laravel::testing::prelude::*;
use lavacrab_pluginkit::PluginKit;
use lavacrab_pluginkit_wasm::WasmHost;
use serde_json::json;

fn create() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            let wasm = WasmHost::new()
                .event("thing.happened", "When something happens")
                .event("misbehave", "Trouble")
                .action("notes.add", "Add notes", |_| async { Ok(json!(null)) });
            providers.add(PluginKit::new().source(wasm));
        })
        .with_env("DB_CONNECTION", "postgres")
        .with_env("DATABASE_URL", support::database())
        .refresh_database()
        .create()
}

async fn time<F: Future>(runs: u32, mut run: impl FnMut() -> F) -> Duration {
    let start = Instant::now();
    for _ in 0..runs {
        run().await;
    }
    start.elapsed() / runs
}

#[laravel::test(app = create)]
#[ignore = "prints timings; run on demand"]
async fn host_costs(_app: Application) -> laravel::Result<()> {
    let module = support::probe();
    let wasm = laravel::resolve::<WasmHost>().await?;
    let kit = laravel::resolve::<PluginKit>().await?;

    // The first compile also starts the engine.
    let first = time(1, || wasm.inspect(&module)).await;
    let compile = time(5, || wasm.inspect(&module)).await;
    wasm.upload(module.clone()).await.unwrap();
    kit.install("probe").await.unwrap();
    kit.list().await?;

    let (fail, ada) = (json!({ "how": "fail" }), json!({ "name": "Ada" }));
    let bare = time(200, || wasm.emit("misbehave", &fail)).await;
    let busy = time(200, || wasm.emit("thing.happened", &ada)).await;
    let share_cold = time(1, || kit.shared()).await;
    let share_warm = time(1000, || kit.shared()).await;

    println!();
    println!("module size                      {:>8} KiB", module.len() / 1024);
    println!("first compile, engine included   {first:>12.2?}");
    println!("compile and describe             {compile:>12.2?}");
    println!("event: fresh sandbox, no I/O     {bare:>12.2?}");
    println!("event: storage twice and action  {busy:>12.2?}");
    println!("share: asking the plugin         {share_cold:>12.2?}");
    println!("share: reused                    {share_warm:>12.2?}");

    Ok(())
}
