//! Live Postgres proofs for fleet output destinations (`M268_003` §3) and
//! workspace default HTTP egress inheritance (`M268_003` §2).

use af_core::error_code;
use af_wire::output_verb::OutputMode;
use af_wire::policy::HttpEgress;
use afd_api_wire::fleet::PatchFleetRequest;
use afd_api_wire::mcp::NullablePatch;

use super::fixture::{Fixture, now, patch, valid};
use super::mint;

#[tokio::test]
async fn should_reject_unconnected_output_provider() {
    let f = Fixture::create().await;
    let fleet = f
        .creations
        .create(f.access(), &valid(f.request(&mint())), now())
        .await
        .expect("fleet created")
        .fleet;

    let set_slack = PatchFleetRequest {
        output_provider: NullablePatch::Set("slack".to_owned()),
        output_address: NullablePatch::Set("C01234567".to_owned()),
        output_mode: NullablePatch::Set("quiet_ok".to_owned()),
        ..patch()
    };
    let refused = f
        .creations
        .patch(f.access(), &fleet.id, Some(&fleet.etag), &valid(set_slack))
        .await
        .expect_err("unconnected slack must be refused");
    assert_eq!(refused.code(), error_code::INVALID_REQUEST);
    assert!(refused.detail().contains("Integrations"));

    // Connect Slack in connector.installs and retry.
    sqlx::query(
        "INSERT INTO connector.installs \
         (id, provider, external_account_id, workspace_id, created_at, updated_at) \
         VALUES ($1, 'slack', $2, $3, now(), now())",
    )
    .bind(mint())
    .bind(format!("T-{}", mint()))
    .bind(&f.workspace)
    .execute(&mut *f.connection().await)
    .await
    .expect("seed connected slack install");

    let connected_patch = PatchFleetRequest {
        output_provider: NullablePatch::Set("slack".to_owned()),
        output_address: NullablePatch::Set("C01234567".to_owned()),
        output_mode: NullablePatch::Set("quiet_ok".to_owned()),
        ..patch()
    };
    let updated = f
        .creations
        .patch(
            f.access(),
            &fleet.id,
            Some(&fleet.etag),
            &valid(connected_patch),
        )
        .await
        .expect("connected slack accepted");
    assert_eq!(updated.output_provider.as_deref(), Some("slack"));
    assert_eq!(updated.output_address.as_deref(), Some("C01234567"));
    assert_eq!(updated.output_mode, Some(OutputMode::QuietOk));

    let clear_patch = PatchFleetRequest {
        output_provider: NullablePatch::Clear,
        output_address: NullablePatch::Clear,
        output_mode: NullablePatch::Clear,
        ..patch()
    };
    let cleared = f
        .creations
        .patch(
            f.access(),
            &fleet.id,
            Some(&updated.etag),
            &valid(clear_patch),
        )
        .await
        .expect("clearing output succeeds");
    assert_eq!(cleared.output_provider, None);
    assert_eq!(cleared.output_address, None);
    assert_eq!(cleared.output_mode, None);
    f.cleanup().await;
}

#[tokio::test]
async fn integration_workspace_default_egress_inherited_on_create() {
    let f = Fixture::create().await;
    let public_ws = mint();
    sqlx::query(
        "INSERT INTO identity.workspaces \
         (id, tenant_id, name, default_http_egress, created_at) \
         VALUES ($1, $2, 'public-default-ws', 'public', now())",
    )
    .bind(&public_ws)
    .bind(&f.tenant)
    .execute(&mut *f.connection().await)
    .await
    .expect("insert workspace with default_http_egress = public");

    let access = afd_fleet_lifecycle::Access {
        workspace: &public_ws,
        ..f.access()
    };
    let created = f
        .creations
        .create(access, &valid(f.request(&mint())), now())
        .await
        .expect("fleet created in public-default workspace")
        .fleet;
    assert_eq!(created.http_egress, HttpEgress::Public);
    f.cleanup().await;
}

#[tokio::test]
async fn invalid_output_patches_preserve_the_route_and_its_etag() {
    use serde_json::json;

    let f = Fixture::create().await;
    let fleet = f
        .creations
        .create(f.access(), &valid(f.request(&mint())), now())
        .await
        .expect("fleet created")
        .fleet;
    for (fields, detail) in [
        (
            json!({"output_provider":"mail", "output_address":"updates"}),
            "output_provider must",
        ),
        (
            json!({"output_provider":"slack", "output_address":"  "}),
            "output_address must",
        ),
        (
            json!({"output_provider":"slack", "output_address":"general"}),
            "channel ID",
        ),
        (
            json!({"output_provider":"slack"}),
            "set or cleared together",
        ),
        (json!({"output_mode":"sometimes"}), "output_mode must"),
        (json!({"output_mode":"quiet_ok"}), "cannot be set"),
    ] {
        let changes: PatchFleetRequest = serde_json::from_value(fields).expect("patch");
        let rejected = f
            .creations
            .patch(f.access(), &fleet.id, Some(&fleet.etag), &valid(changes))
            .await
            .expect_err("invalid route");
        assert_eq!(rejected.code(), error_code::INVALID_REQUEST);
        assert!(rejected.detail().contains(detail), "{}", rejected.detail());
    }
    let stored = f
        .creations
        .read(f.access(), &fleet.id)
        .await
        .expect("stored fleet");
    assert_eq!(stored.etag, fleet.etag);
    assert_eq!(
        (
            stored.output_provider,
            stored.output_address,
            stored.output_mode
        ),
        (None, None, None)
    );
    f.cleanup().await;
}
