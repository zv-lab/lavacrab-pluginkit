use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("wasm_plugins", |table| {
            table.string("key").primary();
            table.string("version");
            // The manifest the plugin gave when it was uploaded, as JSON.
            table.text("manifest");
            // The WebAssembly component itself, kept in the database so every server can load it.
            table.binary("module");
            table.timestamps();
        })
        .await?;

    tx.schema()
        .create("wasm_plugin_data", |table| {
            table.string("plugin");
            table.string("key");
            table.text("value");
            table.timestamp("updated_at").nullable();
            table.primary(["plugin", "key"]);
        })
        .await
}
