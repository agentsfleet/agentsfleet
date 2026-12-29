//! Database seeding helpers for the packed CAS end-to-end suite.
#![expect(
    clippy::expect_used,
    reason = "test fixture: database seeding failures must abort the test loudly"
)]

use af_core::id::Uuid7;
use afd_db::test_util::WorkspaceSeed;
use serde_json::json;

use super::s3_server::{ACCESS_KEY, CREDENTIAL_NAME, SECRET_KEY};
use crate::e2e::Scenario;

/// Seeds the platform admin workspace and its encrypted S3 access-pair secret.
pub(crate) async fn seed_s3_custody(scene: &Scenario, admin: &Uuid7) {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    WorkspaceSeed::new(admin, &scene.tenant)
        .name("platform-packed-cas-e2e")
        .at(scene.seeded_at)
        .insert(&mut *conn)
        .await
        .expect("admin workspace seed");
    drop(conn);
    let pair = json!({
        "access_key_id": ACCESS_KEY,
        "secret_access_key": SECRET_KEY,
    })
    .to_string();
    crate::definition_install::seal_kind(
        &scene.booted,
        admin,
        CREDENTIAL_NAME,
        afd_vault::Kind::PlatformKey,
        &pair,
        scene.seeded_at,
    )
    .await;
}

/// Reads the workspace's numeric GitHub App installation identifier.
pub(super) async fn installation_id(scene: &Scenario) -> u64 {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let raw: String = sqlx::query_scalar(
        "SELECT i.external_account_id \
          FROM app.connections i \
          JOIN identity.workspaces w ON w.tenant_id = i.tenant_id \
          WHERE w.id = $1 AND i.provider = $2",
    )
    .bind(&scene.workspace)
    .bind(afd_app::Provider::GitHub.id())
    .fetch_one(&mut *conn)
    .await
    .expect("workspace GitHub installation");
    raw.parse().expect("numeric GitHub installation id")
}
