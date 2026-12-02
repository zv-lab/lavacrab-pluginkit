/// The host and the SDK each carry the WIT contract, so each can be published on its own.
#[test]
fn the_host_and_the_sdk_share_one_contract() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let host = std::fs::read_to_string(root.join("wit/plugin.wit")).unwrap();
    let sdk = std::fs::read_to_string(root.join("../sdk/wit/plugin.wit")).unwrap();

    assert_eq!(
        host.replace("\r\n", "\n"),
        sdk.replace("\r\n", "\n"),
        "copy wasm/wit/plugin.wit to sdk/wit/"
    );
    assert!(host.contains(&format!("package {};", lavacrab_pluginkit_wasm::WIT_PACKAGE)));
}
