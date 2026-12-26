//! Provider resolution through its real selection, default and vault rows.

use af_crypto::entropy::Entropy;
use std::sync::Arc;

use afd_billing::Posture;
use afd_credential::provider::{Added, PLATFORM_MODEL_REF, Providers};
use afd_credential::secrets::Registry;

use super::{Fixture, NOW};

#[tokio::test]
async fn a_self_managed_selection_resolves_from_its_stored_workspace() {
    let fixture = Fixture::create().await;
    let secret = "self-managed-provider";
    fixture
        .seed_with_shape(
            secret,
            br#"{"provider":"openai","api_key":"sk-self-managed"}"#,
            Some("openai"),
            Some(true),
        )
        .await;
    // The ceiling is read from the catalogue rather than the stored entry.
    let model = format!("gpt-fixture-{}", afd_db::test_util::mint_id());
    fixture.seed_catalogue("openai", &model, 64_000).await;
    let store = Providers::new(
        fixture.database.clone(),
        Arc::clone(&fixture.kek),
        Entropy::new(),
    );
    let Added::Stored(entry) = store
        .add_entry(&fixture.tenant, &model, fixture.key(secret), NOW)
        .await
        .expect("an entry over a stored credential is an outcome")
    else {
        panic!("the credential is stored, so the entry stores");
    };

    let resolved = store
        .resolve_reference(&fixture.tenant, entry.id.as_str())
        .await
        .expect("the entry resolves through the tenant workspace");

    assert_eq!(resolved.posture, Posture::SelfManaged);
    assert_eq!(&*resolved.provider, "openai");
    assert_eq!(&*resolved.model, model.as_str());
    assert_eq!(
        resolved.context_cap_tokens, 64_000,
        "resolution reads the exact stored catalogue cap"
    );
    assert_eq!(resolved.api_key().expose(), "sk-self-managed");
    fixture.cleanup().await;
}

#[tokio::test]
async fn the_platform_reference_resolves_the_platform_default() {
    // The reference every tenant that never chose a provider runs on. The
    // default row names the workspace its key lives in; the tenant's own vault
    // is not read.
    let fixture = Fixture::create().await;
    let provider = format!("platform-fixture-{}", afd_db::test_util::mint_id());
    // The platform read selects only a credential whose projection says it
    // holds a key for this provider.
    fixture
        .seed_with_shape(
            &provider,
            br#"{"provider":"anthropic","api_key":"sk-platform"}"#,
            Some(&provider),
            Some(true),
        )
        .await;
    let model = format!("model-fixture-{}", afd_db::test_util::mint_id());
    fixture.seed_catalogue(&provider, &model, 64_000).await;
    let held = fixture
        .seed_platform_default(&provider, &model, 64_000)
        .await;

    let resolved = Providers::new(
        fixture.database.clone(),
        Arc::clone(&fixture.kek),
        Entropy::new(),
    )
    .resolve_reference(&fixture.tenant, PLATFORM_MODEL_REF)
    .await
    .expect("the platform default resolves");

    assert_eq!(resolved.posture, Posture::Platform);
    assert_eq!(&*resolved.provider, provider.as_str());
    assert_eq!(resolved.api_key().expose(), "sk-platform");
    drop(held);
    fixture.cleanup().await;
}

#[tokio::test]
async fn an_undeclared_connector_is_never_injected() {
    // The workspace holds TWO connector handles; the fleet declares one. The
    // run's declared set must carry exactly the one, in both halves — the
    // static map and the mintable list — and nothing of the other. The
    // positive case beside this proves what declared names resolve to; this is
    // the negative it was missing: an undeclared name is not merely absent
    // from the request, it is absent from the answer.
    let fixture = Fixture::create().await;
    fixture
        .seed(
            "github",
            br#"{"integration":"github","installation_id":"42","app_id":"7"}"#,
        )
        .await;
    fixture
        .seed(
            "slack",
            br#"{"integration":"slack","bot_token":"xoxb-never-injected","team_id":"TEAMFIXTURE"}"#,
        )
        .await;
    let connectors = Registry::default();
    let declared = afd_credential::secrets::declared(
        &fixture.vault,
        &fixture.workspace,
        &["github"],
        &connectors,
    )
    .await
    .expect("the one declared credential resolves");
    assert!(
        declared.secrets_map().get("slack").is_none(),
        "the undeclared Slack handle is not in the static map"
    );
    let mintable: Vec<&str> = declared
        .mintable()
        .iter()
        .map(|entry| &*entry.name)
        .collect();
    assert_eq!(
        mintable,
        vec!["github"],
        "only the declared connector is mintable"
    );
    let rendered = format!("{:?}", declared.secrets_map());
    assert!(
        !rendered.contains("xoxb-never-injected"),
        "the undeclared token reaches nothing the run is built from"
    );
    fixture.cleanup().await;
}

#[tokio::test]
async fn declared_credentials_batch_static_and_mintable_rows_without_leaking_handles() {
    let fixture = Fixture::create().await;
    fixture
        .seed_with_shape("static", br#"{"token":"stored-value"}"#, None, None)
        .await;
    fixture
        .seed(
            "github",
            br#"{"integration":"github","installation_id":"42","app_id":"7"}"#,
        )
        .await;
    let connectors = Registry::default();

    let declared = afd_credential::secrets::declared(
        &fixture.vault,
        &fixture.workspace,
        &["static", "github"],
        &connectors,
    )
    .await
    .expect("both declared credentials resolve in one batch");
    assert_eq!(
        declared
            .secrets_map()
            .get("static")
            .and_then(|value| value.get("token"))
            .and_then(serde_json::Value::as_str),
        Some("stored-value")
    );
    assert_eq!(declared.mintable().len(), 1);
    assert_eq!(
        &*declared
            .mintable()
            .first()
            .expect("one mintable entry was counted")
            .name,
        "github"
    );

    let missing = afd_credential::secrets::declared(
        &fixture.vault,
        &fixture.workspace,
        &["absent"],
        &connectors,
    )
    .await
    .expect_err("a declared but absent credential ends the run");
    assert!(missing.is_credential_missing());

    fixture
        .seed_with_shape("invalid", br#""not-an-object""#, None, None)
        .await;
    let invalid = afd_credential::secrets::declared(
        &fixture.vault,
        &fixture.workspace,
        &["invalid"],
        &connectors,
    )
    .await
    .expect_err("a static credential must be a JSON object");
    assert_eq!(invalid.code(), af_core::error_code::VAULT_DATA_INVALID);
    fixture.cleanup().await;
}

#[tokio::test]
async fn inspect_on_reads_slack_team_id_from_connector_installs_with_token_only_vault_bag() {
    let fixture = Fixture::create().await;
    let team_id = format!(
        "T{}",
        fixture
            .workspace
            .as_str()
            .replace('-', "")
            .to_ascii_uppercase()
    );
    let mut connection = fixture.database.acquire().await.expect("an API connection");
    afd_db::test_util::InstallSeed::new("slack", &team_id, &fixture.tenant)
        .insert(&mut *connection)
        .await
        .expect("Slack install row seeds");
    fixture
        .seed_tenant("slack", br#"{"bot_token":"xoxb-pure-secret"}"#)
        .await;

    let inspected = afd_credential::secrets::inspect_on(
        &fixture.vault,
        &mut connection,
        &fixture.tenant,
        &["slack".to_owned()],
        &Registry::SHIPPED,
    )
    .await
    .expect("Slack inspection succeeds");
    assert_eq!(inspected.len(), 1);
    let slack = inspected.first().expect("one inspected Slack entry");
    assert_eq!(slack.integration.as_deref(), Some("slack"));
    assert_eq!(slack.connection_id.as_deref(), Some(team_id.as_str()));
    assert!(slack.usable, "Slack install + bot_token is usable");

    drop(connection);
    fixture.cleanup().await;
}

#[tokio::test]
async fn inspect_on_rejects_slack_without_install_row_or_usable_bot_token() {
    let fixture = Fixture::create().await;
    fixture
        .seed_tenant(
            "slack",
            br#"{"integration":"slack","team_id":"TLEGACY","bot_token":"xoxb-stray"}"#,
        )
        .await;
    let mut connection = fixture.database.acquire().await.expect("an API connection");
    let no_install = inspect_slack(&fixture, &mut connection).await;
    assert!(!no_install.usable);
    assert_eq!(no_install.connection_id, None);
    assert_eq!(no_install.integration, None);

    let team_id = format!("T{}", fixture.workspace.as_str().replace('-', ""));
    afd_db::test_util::InstallSeed::new("slack", &team_id, &fixture.tenant)
        .insert(&mut *connection)
        .await
        .expect("Slack install seeds");
    for bad_body in [
        b"{}".as_slice(),
        br#"{"bot_token":""}"#,
        br#"{"bot_token":42}"#,
    ] {
        sqlx::query("DELETE FROM vault.tenant_secrets WHERE tenant_id = $1 AND key_name = 'slack'")
            .bind(&fixture.tenant)
            .execute(&mut *connection)
            .await
            .expect("clear previous Slack fixture");
        fixture.seed_tenant("slack", bad_body).await;
        let bad = inspect_slack(&fixture, &mut connection).await;
        assert!(!bad.usable);
        assert_eq!(bad.connection_id.as_deref(), Some(team_id.as_str()));
    }
    drop(connection);
    fixture.cleanup().await;
}

#[tokio::test]
async fn inspect_on_rejects_non_canonical_slack_alias_secret() {
    let fixture = Fixture::create().await;
    fixture
        .seed_tenant("slack-alias", br#"{"integration":"slack"}"#)
        .await;
    let mut connection = fixture.database.acquire().await.expect("an API connection");
    let inspected = afd_credential::secrets::inspect_on(
        &fixture.vault,
        &mut connection,
        &fixture.tenant,
        &["slack-alias".to_owned()],
        &Registry::SHIPPED,
    )
    .await
    .expect("alias inspection succeeds");
    let entry = inspected.first().expect("one inspected alias");
    assert!(!entry.usable);
    assert_eq!(entry.integration, None);
    assert_eq!(entry.connection_id, None);
    drop(connection);
    fixture.cleanup().await;
}

async fn inspect_slack(
    fixture: &Fixture,
    connection: &mut sqlx::PgConnection,
) -> afd_credential::secrets::CredentialInspection {
    afd_credential::secrets::inspect_on(
        &fixture.vault,
        connection,
        &fixture.tenant,
        &["slack".to_owned()],
        &Registry::SHIPPED,
    )
    .await
    .expect("Slack inspection succeeds")
    .into_iter()
    .next()
    .expect("one inspected Slack entry")
}

#[tokio::test]
async fn declared_workspace_defaults_skips_vanished_corrupt_and_unusable_rows() {
    let fixture = Fixture::create().await;
    fixture
        .seed_with_shape(
            "good-api",
            br#"{"token":"tok-good","host":"api.good.example"}"#,
            None,
            None,
        )
        .await;
    // Corrupt non-JSON payload and unusable scalar JSON payload.
    fixture.seed("bad-json", b"not-json").await;
    fixture
        .seed_with_shape("bad-shape", b"42", None, None)
        .await;

    let declared = afd_credential::secrets::declared_workspace_defaults(
        &fixture.vault,
        &fixture.workspace,
        &fixture.workspace,
        &["good-api", "vanished-row", "bad-json", "bad-shape"],
        &[],
        &std::collections::BTreeSet::new(),
        &Registry::SHIPPED,
    )
    .await
    .expect("bad or vanished workspace secrets are skipped instead of failing run assembly");
    assert!(declared.secrets_map().contains_key("good-api"));
    assert!(!declared.secrets_map().contains_key("vanished-row"));
    assert!(!declared.secrets_map().contains_key("bad-json"));
    assert!(!declared.secrets_map().contains_key("bad-shape"));
    fixture.cleanup().await;
}
