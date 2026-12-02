use std::collections::HashMap;

use laravel::db;
use laravel::time::Timestamp;
use serde_json::{Map, Value};

/// A plugin as the `plugins` table records it once installed.
#[derive(Debug, Clone)]
pub(crate) struct Record {
    pub(crate) version: String,
    pub(crate) enabled: bool,
    pub(crate) settings: Map<String, Value>,
}

#[derive(db::FromRow)]
struct Row {
    key: String,
    version: String,
    enabled: bool,
    settings: String,
}

pub(crate) async fn load() -> laravel::Result<HashMap<String, Record>> {
    let rows = db::query!("SELECT key, version, enabled, settings FROM plugins")
        .select_as::<Row>()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| {
            // Settings someone mangled by hand fall back to the defaults rather than break every page.
            let settings = serde_json::from_str(&row.settings).unwrap_or_default();
            (
                row.key,
                Record {
                    version: row.version,
                    enabled: row.enabled,
                    settings,
                },
            )
        })
        .collect())
}

fn now() -> Timestamp {
    laravel::now().into()
}

pub(crate) async fn insert(key: &str, version: &str, settings: &Map<String, Value>) -> laravel::Result<()> {
    let settings = Value::Object(settings.clone()).to_string();
    let now = now();
    let enabled = true;
    db::query!(
        "INSERT INTO plugins (key, version, enabled, settings, created_at, updated_at)
         VALUES ({key}, {version}, {enabled}, {settings}, {now}, {now})"
    )
    .insert()
    .await?;

    Ok(())
}

pub(crate) async fn set_enabled(key: &str, version: &str, enabled: bool) -> laravel::Result<()> {
    let now = now();
    db::query!("UPDATE plugins SET enabled = {enabled}, version = {version}, updated_at = {now} WHERE key = {key}")
        .update()
        .await?;

    Ok(())
}

pub(crate) async fn set_settings(key: &str, version: &str, settings: &Map<String, Value>) -> laravel::Result<()> {
    let settings = Value::Object(settings.clone()).to_string();
    let now = now();
    db::query!("UPDATE plugins SET settings = {settings}, version = {version}, updated_at = {now} WHERE key = {key}")
        .update()
        .await?;

    Ok(())
}

pub(crate) async fn delete(key: &str) -> laravel::Result<()> {
    db::query!("DELETE FROM plugins WHERE key = {key}").delete().await?;

    Ok(())
}
