use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("plugins", |table| {
            table.string("key").primary();
            // The plugin's version when it was installed or last configured.
            table.string("version");
            table.boolean("enabled").default(true);
            // The plugin's settings as a JSON object, kept as text so every database stores it alike.
            table.text("settings");
            table.timestamps();
        })
        .await
}
