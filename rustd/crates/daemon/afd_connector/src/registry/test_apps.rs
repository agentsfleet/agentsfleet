//! Published apps for the suites, since the daemon ships no row of its own.
#![expect(
    clippy::expect_used,
    reason = "a test fixture whose precondition fails should stop the suite loudly"
)]

use serde_json::{Value, json};

use super::catalogue::App;
use crate::Provider;

/// One entry for each app this daemon has code for, shaped as the playbook's
/// `apps.json` shapes them. The parameters are in the order JSONB returns them.
const NATIVE_ENTRIES: &str = include_str!("test_native_apps.json");

/// An entry for `id`, reached over an MCP server and shaped the same way.
///
/// Derived from the id alone, so two suites sharing the lane's database publish
/// the same row for the same app.
#[must_use]
pub fn app_entry(id: &str) -> Value {
    let vendor = id.trim_end_matches("-mcp");
    json!({
        "id": id,
        "name": vendor,
        "description": "A fixture app",
        "keywords": [],
        "resource": format!("https://mcp.{vendor}.com/mcp"),
        "authorize_url": format!("https://mcp.{vendor}.com/authorize"),
        "token_url": format!("https://mcp.{vendor}.com/token"),
        "client_auth": "client_secret_post",
        "scopes": ["read", "write"],
        "send_resource": true,
        "token": null,
        "retired": false,
    })
}

/// The entry for an app this daemon has code for.
///
/// # Panics
/// When `provider` is a hosted app, whose entry is [`app_entry`]'s.
#[must_use]
pub fn native_entry(provider: Provider) -> Value {
    let entries: Vec<Value> = serde_json::from_str(NATIVE_ENTRIES).expect("the fixture is JSON");
    entries
        .into_iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(provider.id()))
        .expect("every app with code of its own has a fixture entry")
}

/// `entry` with the fields of `changes` written over it.
///
/// # Panics
/// When either is not a JSON object.
#[must_use]
pub fn with(mut entry: Value, changes: &Value) -> Value {
    let fields = entry.as_object_mut().expect("an entry is an object");
    fields.extend(changes.as_object().expect("so are its changes").clone());
    entry
}

/// The app `entry` describes, without a database, when a daemon can use it.
#[must_use]
pub fn read(mut entry: Value) -> Option<&'static App> {
    let id = entry.as_object_mut()?.remove("id")?;
    App::from_row(id.as_str()?, entry)
}

/// The app [`native_entry`] describes, without a database.
///
/// # Panics
/// As [`native_entry`].
#[must_use]
pub fn native_app(provider: Provider) -> &'static App {
    read(native_entry(provider)).expect("a well-formed entry")
}

/// The provider [`app_entry`] describes, without a database.
///
/// # Panics
/// When `id` is not one a hosted app may have.
#[must_use]
pub fn hosted_app(id: &str) -> Provider {
    read(app_entry(id)).expect("a well-formed entry").provider()
}

/// Publishes `entry` in `lane` as the migrator, over any earlier row for it.
///
/// # Panics
/// When a daemon could not use the entry, or as [`publish_row`].
#[cfg(feature = "test-util")]
pub async fn publish_app(lane: &afd_db::test_util::TestDatabase, entry: Value) -> Provider {
    publish_row(lane, &entry).await;
    read(entry).expect("a well-formed entry").provider()
}

/// [`publish_app`], for an entry no daemon need be able to use.
///
/// # Panics
/// When the lane's database refuses the write.
#[cfg(feature = "test-util")]
pub async fn publish_row(lane: &afd_db::test_util::TestDatabase, entry: &Value) {
    let database = lane.open(afd_db::config::DbRole::Migrator, &[]).await;
    let mut connection = database.acquire().await.expect("a migrator connection");
    sqlx::query(include_str!("publish_test_app.sql"))
        .bind(entry)
        .execute(&mut *connection)
        .await
        .expect("the app row must upsert");
}
