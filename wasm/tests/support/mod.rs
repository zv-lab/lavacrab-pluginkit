use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

/// The test plugin, built for WebAssembly once per run.
pub fn probe() -> Vec<u8> {
    static MODULE: OnceLock<Vec<u8>> = OnceLock::new();
    MODULE
        .get_or_init(|| {
            let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
            // A separate target directory, so this build doesn't wait on the one running the tests.
            let target = workspace.join("target").join("wasm-fixtures");
            let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned()))
                .current_dir(&workspace)
                .args([
                    "build",
                    "--quiet",
                    "--release",
                    "--target",
                    "wasm32-wasip2",
                    "-p",
                    "lavacrab-pluginkit-test-plugin",
                ])
                .arg("--target-dir")
                .arg(&target)
                .status()
                .expect("cargo runs");
            assert!(
                status.success(),
                "the test plugin builds; is the wasm32-wasip2 target installed?"
            );
            std::fs::read(target.join("wasm32-wasip2/release/lavacrab_pluginkit_test_plugin.wasm")).unwrap()
        })
        .clone()
}

/// A PostgreSQL database the tests may copy, `PLUGINKIT_TEST_DATABASE_URL` or a local default.
pub fn database() -> String {
    std::env::var("PLUGINKIT_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:password@127.0.0.1:5432/pluginkit_test".to_owned())
}
