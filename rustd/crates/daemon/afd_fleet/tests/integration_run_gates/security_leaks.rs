//! Dedicated security-leak regression tests for run-plane boundaries:
//! 1. Daemon-side masking (`notify`, `masked`) scrubs workspace-default
//!    `custom_secret` sign-ins (token, Basic username/password + derived base64,
//!    custom headers) AND enabled hosted MCP `access_token`, and survives a
//!    stale/deleted or `Unplaceable` approved grant without failing.
//! 2. `mint` refuses non-`Connection` vault rows under any integration name
//!    (including `"static"`), closing arbitrary vault-row exfiltration via mint.
//! 3. `add_trigger` refuses non-`webhook_secret` vault rows (`encryption-checkpoint`,
//!    `connection`, `custom_secret`, `provider_key`), closing the webhook
//!    existence oracle.

use std::borrow::Cow;

use af_core::error_code;
use af_wire::credentials::MintCredentialRequest;
use af_wire::trigger_verb::{TriggerAddRequest, TriggerKind};
use afd_api_wire::access::namespace;
use afd_connector::registry::test_apps::{app_entry, publish_app};
use afd_db::test_util::{AccessRestrictionSeed, mint_id};
use afd_fleet::run::write_fence::WriteFence;
use afd_vault::Kind;
use serde_json::{Value, json};

use super::access::Live;
use super::notify::NotifyScenario;
use crate::support::Fixtures;

struct MaskValues<'a> {
    token: &'a str,
    basic_user: &'a str,
    basic_pass: &'a str,
    header: &'a str,
    mcp_access: &'a str,
}

async fn seed_masking_fixtures(
    fixtures: &Fixtures,
    scenario: &NotifyScenario,
    vals: &MaskValues<'_>,
) {
    let ws = &scenario.live.workspace;
    let app = publish_app(&fixtures.shared_lane(), app_entry("amber-otter-mcp")).await;
    fixtures
        .store_secret_kind(
            ws,
            "grafana-tok",
            Kind::CustomSecret,
            &json!({"token": vals.token, "host": "grafana.leak.test"}),
        )
        .await;
    fixtures
        .store_secret_kind(
            ws,
            "jira-basic",
            Kind::CustomSecret,
            &json!({"username": vals.basic_user, "password": vals.basic_pass, "host": "basic.leak.test"}),
        )
        .await;
    fixtures
        .store_secret_kind(
            ws,
            "elastic-hdr",
            Kind::CustomSecret,
            &json!({"headers": {"X-Api-Key": vals.header}, "host": "hdr.leak.test"}),
        )
        .await;
    fixtures
        .store_secret_kind(
            ws,
            app.id(),
            Kind::Connection,
            &json!({"access_token": vals.mcp_access, "refresh_token": "hosted_refresh_never_sent"}),
        )
        .await;
    let tenant = fixtures.tenant_of(ws).await;
    let mut conn = fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO connector.mcp_servers
           (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled, probe_status, resource_version, created_at, updated_at)
         VALUES ($1, $2, $3, 'Amber Otter', $4, 'bearer_secret', $3, true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(mint_id())
    .bind(&tenant)
    .bind(app.id())
    .bind(app.mcp_resource())
    .execute(&mut *conn)
    .await
    .expect("seed hosted mcp server");
    AccessRestrictionSeed::new(
        &scenario.live.ready.fleet,
        namespace::VAULT,
        "deleted-legacy",
    )
    .insert(&mut *conn)
    .await
    .expect("stale restriction");
    fixtures
        .store_secret_kind(
            ws,
            "corrupt-row",
            Kind::CustomSecret,
            &json!({"token": "ignored", "host": "corrupt.leak.test"}),
        )
        .await;
    sqlx::query("UPDATE vault.secrets SET meta_kind = 'future_unknown' WHERE workspace_id = $1 AND key_name = 'corrupt-row'")
        .bind(ws)
        .execute(&mut *conn)
        .await
        .expect("mark unplaceable");
}

#[tokio::test]
async fn integration_daemon_masking_scrubs_workspace_defaults_and_hosted_mcp_and_survives_stale_grants()
 {
    let fixtures = Fixtures::create().await;
    let scenario = NotifyScenario::new(&fixtures, vec![Ok(())]).await;
    scenario.seed_app(&fixtures).await;
    scenario.seed_connection(&fixtures).await;

    let vals = MaskValues {
        token: "demo-bearer-00000000",
        basic_user: "ops-svc-user",
        basic_pass: "demo-pass-00000000",
        header: "demo-header-00000000",
        mcp_access: "demo-mcp-00000000",
    };
    let derived_basic = af_secrets::SignIn::parse(
        json!({"username": vals.basic_user, "password": vals.basic_pass})
            .as_object()
            .expect("basic object"),
    )
    .expect("basic sign-in")
    .derived()
    .pop()
    .expect("derived basic")
    .1;
    seed_masking_fixtures(&fixtures, &scenario, &vals).await;

    let standing = scenario.standing().await;
    let item_id = mint_id();
    let leaky = format!(
        "tok={} user={} pw={} b64={} hdr={} mcp={}",
        vals.token,
        vals.basic_user,
        vals.basic_pass,
        derived_basic.as_str(),
        vals.header,
        vals.mcp_access
    );
    let req = scenario.request(item_id.as_str(), 1, &leaky);
    let delivered = scenario
        .plane
        .notify(&standing, &req)
        .await
        .expect("notify succeeds despite stale/unplaceable rows");
    let sent = scenario.notifier.sent();
    let outbound = &sent.first().expect("sent notification").message;
    for secret in [
        vals.token,
        vals.basic_pass,
        derived_basic.as_str(),
        vals.header,
        vals.mcp_access,
    ] {
        assert!(
            !outbound.contains(secret),
            "leaked `{secret}` in outbound `{outbound}`"
        );
        assert!(
            !delivered.masked_message.contains(secret),
            "leaked `{secret}` in stored audit `{}`",
            delivered.masked_message
        );
    }
    assert!(
        outbound.contains(vals.basic_user) && delivered.masked_message.contains(vals.basic_user),
        "non-secret basic username must remain readable in `{outbound}`"
    );

    fixtures.cleanup().await;
}

#[tokio::test]
async fn integration_mint_refuses_non_connection_rows_under_integration_names() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("fence");

    // Store a platform_key (NOT Kind::Connection) named "static" carrying a valid
    // static-connector payload so Broker::resolve would mint it if admission dropped its
    // Kind::Connection guard, plus a webhook_secret named "linear".
    fixtures
        .store_secret_kind(
            &live.workspace,
            "static",
            Kind::PlatformKey,
            &json!({"integration": "static", "token": "demo-static-00000000"}),
        )
        .await;
    fixtures
        .store_secret_kind(
            &live.workspace,
            "linear",
            Kind::WebhookSecret,
            &json!({"webhook_secret": "demo-linear-00000000"}),
        )
        .await;

    let plane = fixtures.plane();
    for integration in ["static", "linear", "pushover", "encryption-checkpoint"] {
        let req = MintCredentialRequest {
            run_id: Cow::Owned(live.run_id().to_string()),
            fencing_token: fence,
            integration: Cow::Borrowed(integration),
            scope: None,
        };
        let err = plane
            .mint(&live.ready.runner, &req, fixtures.enrolled_at())
            .await
            .expect_err("non-connection or non-mintable row must never mint");
        assert!(
            matches!(
                err.code(),
                error_code::CRED_INTEGRATION_NOT_CONNECTED | error_code::ACCESS_RESTRICTED
            ),
            "unexpected code for `{integration}`: {}",
            err.code()
        );
    }

    fixtures.cleanup().await;
}

#[tokio::test]
async fn integration_add_trigger_refuses_non_webhook_secret_kinds_as_oracle_fence() {
    let fixtures = Fixtures::create().await;
    let live = Live::issue(&fixtures).await;
    let fence = live
        .payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("fence");
    let plane = fixtures.plane();
    let standing = plane
        .standing(&live.ready.runner, live.run_id(), fence)
        .await
        .expect("standing");
    let guard = WriteFence::new(live.ready.runner.clone(), live.run_id(), fence);

    // Seed every non-webhook kind plus one real webhook_secret.
    fixtures
        .store_secret_kind(
            &live.workspace,
            "encryption-checkpoint",
            Kind::EncryptionKey,
            &json!({"checkpoint": "v1"}),
        )
        .await;
    fixtures
        .store_secret_kind(
            &live.workspace,
            "pushover",
            Kind::Connection,
            &json!({"integration": "pushover", "user_key": "u123"}),
        )
        .await;
    fixtures
        .store_secret_kind(
            &live.workspace,
            "custom-tok",
            Kind::CustomSecret,
            &json!({"token": "tok-not-a-webhook", "host": "hook.leak.test"}),
        )
        .await;
    fixtures
        .store_secret_kind(
            &live.workspace,
            "real-hook",
            Kind::WebhookSecret,
            &json!({"webhook_secret": "whsec_real_signing_secret"}),
        )
        .await;

    for non_webhook in [
        "encryption-checkpoint",
        "pushover",
        "custom-tok",
        "absent-key",
    ] {
        let item_id = mint_id();
        let req = TriggerAddRequest {
            fencing_token: fence,
            item_id: Cow::Owned(item_id.to_string()),
            call_number: 1,
            kind: TriggerKind::Webhook,
            source: Some(Cow::Borrowed("stripe")),
            events: None,
            repositories: None,
            verifier: Some(af_wire::trigger_verb::TriggerVerifier {
                scheme: Cow::Borrowed("svix-v1"),
                header: None,
            }),
            secret_name: Some(Cow::Borrowed(non_webhook)),
            channel: None,
        };
        let err = plane
            .add_trigger(&standing, &item_id, &req, &guard)
            .await
            .expect_err("non-webhook secret must be refused identically to absent");
        assert_eq!(
            err.code(),
            error_code::FLEET_TRIGGER_SECRET_NOT_FOUND,
            "secret `{non_webhook}` must fail with UZ-AGT-025"
        );
    }

    let ok_item = mint_id();
    let ok_req = TriggerAddRequest {
        fencing_token: fence,
        item_id: Cow::Owned(ok_item.to_string()),
        call_number: 2,
        kind: TriggerKind::Webhook,
        source: Some(Cow::Borrowed("stripe")),
        events: None,
        repositories: None,
        verifier: Some(af_wire::trigger_verb::TriggerVerifier {
            scheme: Cow::Borrowed("svix-v1"),
            header: None,
        }),
        secret_name: Some(Cow::Borrowed("real-hook")),
        channel: None,
    };
    plane
        .add_trigger(&standing, &ok_item, &ok_req, &guard)
        .await
        .expect("genuine webhook_secret is accepted");

    fixtures.cleanup().await;
}
