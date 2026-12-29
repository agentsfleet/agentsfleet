//! Fixture seeding across all five `prepare_delivery_metadata.sql` branches.

use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::secret::Kek;
use af_fleet_runtime::config::HttpEgress;
use afd_api_wire::access::namespace;
use afd_app::registry::test_apps::app_entry;
use afd_db::test_util::{AccessRestrictionSeed, FleetRepositorySeed, mint_id};
use afd_vault::Kind;
use serde_json::json;

use super::super::chat::Chat;
use crate::report_seed::FIXTURE_KEK_HEX;

#[derive(Debug)]
struct McpServerRow<'a> {
    id: Uuid7,
    name: &'a str,
    display: &'a str,
    url: &'a str,
    auth_kind: &'a str,
    secret_name: Option<&'a str>,
    enabled: bool,
}

/// Seeds restrictions and checkout repositories in ascending `created_at` order
/// (reverse lexical order) to verify `ORDER BY created_at, id`.
async fn seed_restrictions_and_repos(chat: &Chat) {
    chat.fixtures
        .set_network(&chat.fleet, HttpEgress::Public.as_str(), false)
        .await;
    chat.fixtures
        .restrict_vault(&chat.fleet, "blocked-secret")
        .await;
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    AccessRestrictionSeed::new(&chat.fleet, namespace::MCP, "blocked-mcp")
        .at(af_core::clock::now())
        .insert(&mut *conn)
        .await
        .expect("restrict blocked-mcp");
    let first_extra = af_core::clock::after(af_core::clock::now(), Duration::from_secs(1));
    let second_extra = af_core::clock::after(first_extra, Duration::from_secs(1));
    FleetRepositorySeed::new(&chat.fleet, "github", "acme/zeta")
        .base_branch("release")
        .at(first_extra)
        .insert(&mut *conn)
        .await
        .expect("seed acme/zeta");
    FleetRepositorySeed::new(&chat.fleet, "github", "acme/alpha")
        .at(second_extra)
        .insert(&mut *conn)
        .await
        .expect("seed acme/alpha");
}

/// Publishes one hosted OAuth MCP app into the isolated database's
/// `app.catalog` and seals its organization `connection` row.
async fn publish_hosted_mcp_app(chat: &Chat, owner: &afd_db::Db, id: &str) -> (String, String) {
    let entry = app_entry(id);
    let slug = entry
        .get("id")
        .and_then(serde_json::Value::as_str)
        .expect("hosted id")
        .to_owned();
    let resource = entry
        .get("resource")
        .and_then(serde_json::Value::as_str)
        .expect("hosted resource")
        .to_owned();
    sqlx::query(
        "INSERT INTO app.catalog (provider, manifest, created_at, updated_at) \
         SELECT $1::jsonb->>'id', $1::jsonb - 'id', now(), now() \
         ON CONFLICT (provider) DO UPDATE \
         SET manifest = EXCLUDED.manifest, updated_at = EXCLUDED.updated_at",
    )
    .bind(&entry)
    .execute(&mut *owner.acquire().await.expect("owner conn"))
    .await
    .expect("publish hosted app in isolated catalog");
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            &slug,
            Kind::Connection,
            &json!({"access_token": "hosted-access-fixture"}),
        )
        .await;
    (slug, resource)
}

impl<'a> McpServerRow<'a> {
    fn bearer(
        id: Uuid7,
        name: &'a str,
        display: &'a str,
        url: &'a str,
        secret_name: &'a str,
    ) -> Self {
        Self {
            id,
            name,
            display,
            url,
            auth_kind: "bearer_secret",
            secret_name: Some(secret_name),
            enabled: true,
        }
    }

    fn unauthenticated(name: &'a str, display: &'a str, url: &'a str, enabled: bool) -> Self {
        Self {
            id: mint_id(),
            name,
            display,
            url,
            auth_kind: "none",
            secret_name: None,
            enabled,
        }
    }
}

fn mcp_server_rows<'a>(
    docs_id: Uuid7,
    docs_token_key: &'a str,
    hosted_slug: &'a str,
    hosted_resource: &'a str,
) -> [McpServerRow<'a>; 5] {
    [
        McpServerRow::bearer(
            docs_id,
            "docs-mcp",
            "Docs MCP",
            "https://docs.example.test/mcp",
            docs_token_key,
        ),
        McpServerRow::bearer(
            mint_id(),
            hosted_slug,
            "Amber Otter",
            hosted_resource,
            hosted_slug,
        ),
        McpServerRow::unauthenticated(
            "blocked-mcp",
            "Blocked MCP",
            "https://blocked.example.test/mcp",
            true,
        ),
        McpServerRow::unauthenticated(
            "disabled-mcp",
            "Disabled MCP",
            "https://disabled.example.test/mcp",
            false,
        ),
        McpServerRow::bearer(
            mint_id(),
            "orphan-mcp",
            "Orphan MCP",
            "https://orphan.example.test/mcp",
            "mcp:missing-secret",
        ),
    ]
}

async fn insert_mcp_server_rows(
    conn: &mut sqlx::PgConnection,
    tenant: &Uuid7,
    rows: &[McpServerRow<'_>],
) {
    for row in rows {
        sqlx::query(
            "INSERT INTO app.mcp_servers \
             (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled, \
              probe_status, resource_version, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, '{}'::jsonb, 1, now(), now())",
        )
        .bind(&row.id)
        .bind(tenant)
        .bind(row.name)
        .bind(row.display)
        .bind(row.url)
        .bind(row.auth_kind)
        .bind(row.secret_name)
        .bind(row.enabled)
        .execute(&mut *conn)
        .await
        .expect("insert mcp server");
    }
}

/// Seeds custom, hosted, restricted, disabled, and orphan MCP servers plus
/// the matching `app.catalog` row and `vault.tenant_secrets` credentials.
async fn seed_mcp_servers(chat: &Chat, owner: &afd_db::Db) -> (String, String) {
    let tenant = chat.fixtures.tenant_of(&chat.workspace).await;
    let docs_id = mint_id();
    let docs_token_key = afd_vault::tenant::mcp_token_key(&docs_id);
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            &docs_token_key,
            Kind::McpToken,
            &json!({"token": "docs-token-fixture"}),
        )
        .await;
    let (hosted_slug, hosted_resource) =
        publish_hosted_mcp_app(chat, owner, "amber-otter-mcp").await;

    let rows = mcp_server_rows(docs_id, &docs_token_key, &hosted_slug, &hosted_resource);
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    insert_mcp_server_rows(&mut conn, &tenant, &rows).await;
    (docs_token_key, hosted_slug)
}

async fn seed_hostless_custom_secret(chat: &Chat) {
    let kek = Kek::from_hex(FIXTURE_KEK_HEX).expect("lane kek");
    let hostless_env = af_crypto::envelope::Sealer::new()
        .seal(
            &kek,
            &af_crypto::aad::Aad::new(chat.workspace.as_str(), "hostless-secret"),
            br#"{"token":"tok_hostless"}"#,
        )
        .expect("seal hostless");
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO vault.secrets \
         (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
          secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, meta_shape, \
          meta_host, created_at, updated_at) \
         VALUES ($1, $2, 'hostless-secret', $3, $4, $5, $6, $7, $8, $9, 'custom_secret', \
                 'token', NULL, now(), now())",
    )
    .bind(mint_id())
    .bind(&chat.workspace)
    .bind(hostless_env.wrapped_dek())
    .bind(hostless_env.dek_nonce().as_slice())
    .bind(hostless_env.dek_tag().as_slice())
    .bind(hostless_env.payload_nonce().as_slice())
    .bind(hostless_env.payload_ciphertext())
    .bind(hostless_env.payload_tag().as_slice())
    .bind(hostless_env.kek_version())
    .execute(&mut *conn)
    .await
    .expect("seed hostless custom secret");
}

/// Seeds workspace secrets (custom, restricted, hostless, provider key) and
/// non-on-demand organization connections (`pushover`; `github` is already
/// seeded by `Chat::open_in`).
async fn seed_workspace_and_tenant_secrets(chat: &Chat) {
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            "stripe",
            Kind::CustomSecret,
            &json!({"token": "sk_live_fixture", "host": "api.stripe.com"}),
        )
        .await;
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            "blocked-secret",
            Kind::CustomSecret,
            &json!({"token": "tok_blocked", "host": "api.blocked.test"}),
        )
        .await;
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            "openai",
            Kind::ProviderKey,
            &json!({"provider": "openai", "api_key": "sk-openai-fixture"}),
        )
        .await;
    seed_hostless_custom_secret(chat).await;
    chat.fixtures
        .store_secret_kind(
            &chat.workspace,
            "pushover",
            Kind::Connection,
            &json!({"user_key": "pushover-user-fixture"}),
        )
        .await;
}

/// Seeds rows across all 5 `prepare_delivery_metadata.sql` branches.
pub(super) async fn seed_all_delivery_metadata_branches(
    chat: &Chat,
    owner: &afd_db::Db,
) -> (String, String) {
    seed_restrictions_and_repos(chat).await;
    let mcp = seed_mcp_servers(chat, owner).await;
    seed_workspace_and_tenant_secrets(chat).await;
    mcp
}
