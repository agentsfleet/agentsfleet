//! What a run's `request_access` refuses, what is already covered by workspace
//! defaults, and what raises a restore card (including Slack & Pushover when
//! explicitly restricted on the fleet).

use super::access::{Live, SENTRY, answer, rows};
use super::*;

use af_core::error_code;
use afd_approval::{Decision, Requested};
use afd_connector::registry::test_apps::{app_entry, publish_app};
use serde_json::json;

use crate::grants::GITHUB;

/// The code `asked` was refused with.
fn refused(asked: afd_fleet::Result<Requested>) -> Option<error_code::ErrorCode> {
    asked.err().map(|refusal| refusal.code())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_request_access_refuses_invalid_targets_without_writes() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;

    // 1. Secret the workspace vault does not hold.
    let no_secret = live.ask(&fixtures, SENTRY).await;
    assert_eq!(
        refused(no_secret),
        Some(error_code::FLEET_ACCESS_NAME_NOT_FOUND)
    );

    // 2. Integration the workspace never connected.
    let unconnected = live.ask(&fixtures, GITHUB).await;
    assert_eq!(
        refused(unconnected),
        Some(error_code::FLEET_PROVIDER_NOT_CONNECTED)
    );

    // 3. Legacy hostless secret stored directly without a readable host.
    let kek =
        af_crypto::secret::Kek::from_hex(crate::report_seed::FIXTURE_KEK_HEX).expect("lane kek");
    let envelope = af_crypto::envelope::Sealer::new()
        .seal(
            &kek,
            &af_crypto::aad::Aad::new(live.workspace.as_str(), SENTRY),
            br#"{"token":"fixture"}"#,
        )
        .expect("seal legacy hostless");
    let mut conn = fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO vault.secrets \
           (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, \
            secret_nonce, secret_ciphertext, secret_tag, kek_version, meta_kind, meta_shape, meta_host, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'custom_secret', 'token', NULL, now(), now())",
    )
    .bind(afd_db::test_util::mint_id())
    .bind(&live.workspace)
    .bind(SENTRY)
    .bind(envelope.wrapped_dek())
    .bind(envelope.dek_nonce().as_slice())
    .bind(envelope.dek_tag().as_slice())
    .bind(envelope.payload_nonce().as_slice())
    .bind(envelope.payload_ciphertext())
    .bind(envelope.payload_tag().as_slice())
    .bind(envelope.kek_version())
    .execute(&mut *conn)
    .await
    .expect("seed legacy hostless secret");
    drop(conn);
    let hostless = live.ask(&fixtures, SENTRY).await;
    assert_eq!(refused(hostless), Some(error_code::INVALID_REQUEST));

    // 4. Workspace model key (`provider_key`).
    fixtures
        .store_secret_kind(
            &live.workspace,
            "openai",
            afd_vault::Kind::ProviderKey,
            &json!({"provider": "openai", "api_key": "sk-openai-fixture"}),
        )
        .await;
    let model_key = live.ask(&fixtures, "openai").await;
    assert!(
        model_key.is_err(),
        "request_access must refuse a provider_key model secret"
    );

    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (0, 0));
    fixtures.cleanup().await;
}

/// Connected workspace apps (`github`, `slack`, `pushover`) are covered by
/// default with zero approval cards, and raise a restore card when explicitly
/// restricted on the fleet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connected_apps_are_covered_by_default_and_restorable_when_restricted() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    fixtures.connect_github(&live.workspace).await;
    fixtures
        .store_secret_kind(
            &live.workspace,
            "slack",
            afd_vault::Kind::Connection,
            &json!({"provider": "slack", "bot_token": "xoxb-fixture"}),
        )
        .await;

    // Unrestricted: Covered with zero cards or restrictions.
    for name in [GITHUB, "slack"] {
        let covered = live
            .ask(&fixtures, name)
            .await
            .expect("unrestricted app is covered");
        assert_eq!(covered, Requested::Covered, "{name}");
    }
    assert_eq!(rows(&fixtures, &live.ready.fleet).await, (0, 0));

    // Restricted Slack: raises a restore card, and Approve lifts it.
    fixtures.restrict_vault(&live.ready.fleet, "slack").await;
    let raised = live
        .ask(&fixtures, "slack")
        .await
        .expect("restricted slack raises a restore card");
    let Requested::Raised { gate, .. } = raised else {
        unreachable!("expected restore card for restricted slack: {raised:?}");
    };
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    let after = live
        .ask(&fixtures, "slack")
        .await
        .expect("after approve, slack is covered again");
    assert_eq!(after, Requested::Covered);
    fixtures.cleanup().await;
}

/// Enabled remote MCP servers resolve to `ResourceKind::Mcp`, raise a restore
/// card when restricted in the `mcp` namespace, and still resolve cleanly when
/// a same-named vault restriction exists without a backing vault secret.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn enabled_mcp_server_resolves_to_mcp_restore_card_and_handles_vault_overlap() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let tenant = fixtures.tenant_of(&live.workspace).await;
    let mcp_id = afd_db::test_util::mint_id();
    let mut conn = fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO connector.mcp_servers \
         (id, tenant_id, name, display_name, endpoint_url, auth_kind, enabled, probe_status, resource_version, created_at, updated_at) \
         VALUES ($1, $2, 'docs-mcp', 'Docs MCP', 'https://mcp.example.test', 'none', true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(&mcp_id)
    .bind(&tenant)
    .execute(&mut *conn)
    .await
    .expect("insert mcp server");
    drop(conn);

    // Unrestricted MCP server -> Covered.
    assert_eq!(
        live.ask(&fixtures, "docs-mcp").await.expect("covered mcp"),
        Requested::Covered
    );

    // Restricted in `mcp` namespace -> raises restore card, Approve lifts it.
    let mut conn = fixtures.database.acquire().await.expect("conn");
    afd_db::test_util::AccessRestrictionSeed::new(&live.ready.fleet, "mcp", "docs-mcp")
        .at(af_core::clock::now())
        .insert(&mut *conn)
        .await
        .expect("restrict mcp");
    let loaded = afd_fleet::policy::access::Restrictions::read_on(&mut conn, &live.ready.fleet)
        .await
        .expect("read restrictions");
    assert!(loaded.is_mcp_restricted("docs-mcp"));
    drop(conn);
    let raised = live.ask(&fixtures, "docs-mcp").await.expect("raised mcp");
    let Requested::Raised { gate, .. } = raised else {
        unreachable!("expected restore card for restricted mcp: {raised:?}");
    };
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    assert_eq!(
        live.ask(&fixtures, "docs-mcp").await.expect("restored mcp"),
        Requested::Covered
    );

    // Vault restriction with same name but no vault secret still falls back to MCP (Covered).
    fixtures.restrict_vault(&live.ready.fleet, "docs-mcp").await;
    assert_eq!(
        live.ask(&fixtures, "docs-mcp")
            .await
            .expect("mcp fallback when vault secret absent"),
        Requested::Covered
    );

    // A published app the workspace never connected is known by its row alone.
    let app = publish_app(&fixtures.shared_lane(), app_entry("amber-otter-mcp")).await;
    assert_eq!(
        refused(live.ask(&fixtures, app.id()).await),
        Some(error_code::FLEET_PROVIDER_NOT_CONNECTED)
    );

    // Hosted MCP vault connection without an enabled MCP server is refused.
    fixtures
        .store_secret_kind(
            &live.workspace,
            app.id(),
            afd_vault::Kind::Connection,
            &json!({"access_token": "ntn-fixture"}),
        )
        .await;
    assert!(
        live.ask(&fixtures, app.id()).await.is_err(),
        "hosted MCP connection without enabled server must be refused"
    );
    fixtures.cleanup().await;
}

/// Enabled MCP server backed by a differently-named vault secret raises a
/// restore card targeting that secret when vault-restricted, and restricting a
/// provider also blocks `trigger_add` for that provider.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restricted_mcp_secret_and_app_event_trigger_enforce_restrictions() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let keyed_mcp = afd_db::test_util::mint_id();
    let token_key = afd_vault::tenant::mcp_token_key(&keyed_mcp);
    fixtures
        .store_secret_kind(
            &live.workspace,
            &token_key,
            afd_vault::Kind::McpToken,
            &json!({"token": "kb-fixture-key"}),
        )
        .await;
    let tenant = fixtures.tenant_of(&live.workspace).await;
    let mut conn = fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO connector.mcp_servers \
         (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled, probe_status, resource_version, created_at, updated_at) \
         VALUES ($1, $2, 'kb-mcp', 'KB MCP', 'https://kb.example.test', 'bearer_secret', $3, true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(&keyed_mcp)
    .bind(&tenant)
    .bind(&token_key)
    .execute(&mut *conn)
    .await
    .expect("insert keyed mcp server");
    drop(conn);
    fixtures.restrict_vault(&live.ready.fleet, &token_key).await;
    let raised_secret = live
        .ask(&fixtures, "kb-mcp")
        .await
        .expect("vault-restricted mcp secret raises restore card");
    let Requested::Raised { gate, .. } = raised_secret else {
        unreachable!("expected restore card for kb-mcp backing secret: {raised_secret:?}");
    };
    answer(&fixtures, &live.ready.fleet, &gate, Decision::Approved).await;
    assert_eq!(
        live.ask(&fixtures, "kb-mcp")
            .await
            .expect("kb-mcp covered once backing secret restriction is lifted"),
        Requested::Covered
    );

    fixtures.connect_github(&live.workspace).await;
    fixtures.restrict_vault(&live.ready.fleet, GITHUB).await;
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(serde_json::Value::as_u64)
        .expect("fence");
    let plane = fixtures.plane();
    let standing = plane
        .standing(&live.ready.runner, live.run_id(), fence)
        .await
        .expect("live standing");
    let item_id = afd_db::test_util::mint_id();
    let trigger_req = af_wire::trigger_verb::TriggerAddRequest {
        fencing_token: fence,
        item_id: std::borrow::Cow::Borrowed(item_id.as_str()),
        call_number: 1,
        kind: af_wire::trigger_verb::TriggerKind::AppEvent,
        source: Some(std::borrow::Cow::Borrowed(GITHUB)),
        events: Some(vec![std::borrow::Cow::Borrowed("pull_request")]),
        repositories: Some(vec![std::borrow::Cow::Borrowed("acme/widget")]),
        channel: None,
        secret_name: None,
        verifier: None,
    };
    let guard = afd_fleet::run::write_fence::WriteFence::new(
        live.ready.runner.clone(),
        live.run_id(),
        fence,
    );
    let trig_err = plane
        .add_trigger(&standing, &item_id, &trigger_req, &guard)
        .await
        .expect_err("restricted provider must refuse trigger_add");
    assert_eq!(trig_err.code(), error_code::ACCESS_RESTRICTED);
    fixtures.cleanup().await;
}
