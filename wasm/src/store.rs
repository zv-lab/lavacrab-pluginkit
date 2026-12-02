use laravel::db;
use laravel::time::Timestamp;

fn now() -> Timestamp {
    laravel::now().into()
}

/// An uploaded plugin's row, without its module.
#[derive(db::FromRow)]
pub(crate) struct Entry {
    pub(crate) key: String,
    pub(crate) updated_at: Timestamp,
}

#[derive(db::FromRow)]
pub(crate) struct Upload {
    pub(crate) manifest: String,
    pub(crate) module: Vec<u8>,
}

pub(crate) async fn entries() -> laravel::Result<Vec<Entry>> {
    db::query!("SELECT key, updated_at FROM wasm_plugins ORDER BY created_at, key")
        .select_as::<Entry>()
        .await
}

pub(crate) async fn upload(key: &str) -> laravel::Result<Option<Upload>> {
    Ok(
        db::query!("SELECT manifest, module FROM wasm_plugins WHERE key = {key}")
            .select_as::<Upload>()
            .await?
            .into_iter()
            .next(),
    )
}

/// Saves an uploaded plugin, replacing an earlier upload with the same key.
pub(crate) async fn save(key: &str, version: &str, manifest: &str, module: &[u8]) -> laravel::Result<()> {
    let now = now();
    let module = module.to_vec();
    let updated = db::query!(
        "UPDATE wasm_plugins SET version = {version}, manifest = {manifest}, module = {module}, updated_at = {now}
         WHERE key = {key}"
    )
    .update()
    .await?;
    if updated == 0 {
        db::query!(
            "INSERT INTO wasm_plugins (key, version, manifest, module, created_at, updated_at)
             VALUES ({key}, {version}, {manifest}, {module}, {now}, {now})"
        )
        .insert()
        .await?;
    }

    Ok(())
}

pub(crate) async fn delete(key: &str) -> laravel::Result<()> {
    db::query!("DELETE FROM wasm_plugins WHERE key = {key}")
        .delete()
        .await?;
    forget_data(key).await
}

pub(crate) async fn data_get(plugin: &str, key: &str) -> laravel::Result<Option<String>> {
    #[derive(db::FromRow)]
    struct Row {
        value: String,
    }

    Ok(
        db::query!("SELECT value FROM wasm_plugin_data WHERE plugin = {plugin} AND key = {key}")
            .select_as::<Row>()
            .await?
            .into_iter()
            .next()
            .map(|row| row.value),
    )
}

pub(crate) async fn data_set(plugin: &str, key: &str, value: &str) -> laravel::Result<()> {
    let now = now();
    let updated = db::query!(
        "UPDATE wasm_plugin_data SET value = {value}, updated_at = {now} WHERE plugin = {plugin} AND key = {key}"
    )
    .update()
    .await?;
    if updated == 0 {
        db::query!(
            "INSERT INTO wasm_plugin_data (plugin, key, value, updated_at) VALUES ({plugin}, {key}, {value}, {now})"
        )
        .insert()
        .await?;
    }

    Ok(())
}

pub(crate) async fn data_delete(plugin: &str, key: &str) -> laravel::Result<()> {
    db::query!("DELETE FROM wasm_plugin_data WHERE plugin = {plugin} AND key = {key}")
        .delete()
        .await?;

    Ok(())
}

/// Removes everything a plugin stored.
pub(crate) async fn forget_data(plugin: &str) -> laravel::Result<()> {
    db::query!("DELETE FROM wasm_plugin_data WHERE plugin = {plugin}")
        .delete()
        .await?;

    Ok(())
}
