//! Statement, pool-checkout, zero-decrypt, and refusal proofs for standing
//! projection (`live_run.sql` -> `Standing` -> `message` / `sender` / `masked`).
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::borrow::Cow;

use af_core::error_code;
use af_core::id::Uuid7;
use af_wire::message_verb::MessageRequest;
use afd_app::Provider;
use afd_app::slack::ChannelTarget;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window};
use afd_fleet::run::{RunService, Standing};
use afd_turns::{Producer, Reply};
use afd_vault::{Kind, SecretBody};

use crate::report_seed::{DEEP_POOL, Held, held_in};
use crate::seed::seeded_parts;
use crate::support::Fixtures;
use crate::test_integration_report_owes_destination::stage::Stage;

const THREAD: &str = "C0FIXTURE/1700000000.000100";

async fn isolated_stage() -> (Stage, afd_db::Db) {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let (fleet, workspace, tenant, [runner]) = seeded_parts::<1>(&fixtures).await;
    fixtures.seed_wallet(&tenant, DEEP_POOL).await;
    let runs = fixtures.runs();
    (
        Stage {
            fixtures,
            runs,
            fleet,
            workspace,
            tenant,
            runner,
        },
        owner,
    )
}

fn message_req(
    fencing_token: u64,
    text: &'static str,
    channel: Option<&'static str>,
) -> MessageRequest<'static> {
    MessageRequest {
        fencing_token,
        item_id: Cow::Borrowed("0199a0b0-0000-7000-8000-0000000000aa"),
        call_number: 1,
        text: Cow::Borrowed(text),
        channel: channel.map(Cow::Borrowed),
    }
}

async fn assert_sender_and_masked_cost(
    stage: &Stage,
    owner: &afd_db::Db,
    plane: &RunService,
    standing: &Standing,
) {
    // sender() and masked() each skip installed_for: 2 -> 1 SQL, 2 -> 1 acquire.
    let acq_before = stage.fixtures.database.acquires();
    let window = Window::open(owner).await;
    let steer = plane
        .sender(standing, "please check")
        .await
        .expect("sender succeeds");
    let ran = window.close().await;
    assert_eq!(stage.fixtures.database.acquires() - acq_before, 1);
    assert_eq!(ran.total(), 1, "{:?}", ran.statements());
    assert!(
        steer.message.contains("Support Triage"),
        "{}",
        steer.message
    );
    assert_eq!(steer.text, "please check");

    let acq_before = stage.fixtures.database.acquires();
    let window = Window::open(owner).await;
    let masked = plane
        .masked(standing, "clean line")
        .await
        .expect("masked succeeds");
    let ran = window.close().await;
    assert_eq!(stage.fixtures.database.acquires() - acq_before, 1);
    assert_eq!(ran.total(), 1, "{:?}", ran.statements());
    assert_eq!(masked, "clean line");
}

async fn assert_archived_refusals(stage: &Stage, plane: &RunService, run_id: Uuid7, fence: u64) {
    sqlx::query("UPDATE fleet.fleets SET status = 'archived' WHERE id = $1")
        .bind(&stage.fleet)
        .execute(&mut *stage.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("archive fleet");
    let archived = plane
        .standing(&stage.runner, run_id.clone(), fence)
        .await
        .expect("standing still returns archived fleet status");
    assert!(!archived.fleet_is_active());
    assert_eq!(
        plane
            .masked(&archived, "blocked")
            .await
            .expect_err("archived masked refuses")
            .code(),
        error_code::RUN_NOT_FOUND
    );
    assert_eq!(
        plane
            .sender(&archived, "blocked")
            .await
            .expect_err("archived sender refuses")
            .code(),
        error_code::RUN_NOT_FOUND
    );
    assert_eq!(
        plane
            .message(
                &stage.runner,
                run_id,
                &message_req(fence, "blocked", None),
                None,
            )
            .await
            .expect_err("archived message refuses")
            .code(),
        error_code::RUN_NOT_FOUND
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_standing_projects_fleet_and_reply_for_message_and_sender() {
    let (stage, owner) = isolated_stage().await;
    sqlx::query("UPDATE fleet.fleets SET name = 'Support Triage' WHERE id = $1")
        .bind(&stage.fleet)
        .execute(&mut *stage.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("rename fleet");

    let reply = Reply::To {
        app: Provider::Slack.id(),
        address: THREAD,
    };
    stage.admit(Producer::Webhook, "projected", reply).await;
    let (run_id, run) = stage.assign_next(stage.fixtures.enrolled_at()).await;
    let plane = stage.fixtures.plane();
    let fence = run.fence.as_u64();

    let acq_before = stage.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let standing = plane
        .standing(&stage.runner, run_id.clone(), fence)
        .await
        .expect("standing succeeds");
    let ran = window.close().await;
    assert_eq!(stage.fixtures.database.acquires() - acq_before, 1);
    assert_eq!(ran.total(), 1, "{:?}", ran.statements());
    assert_eq!(standing.fleet_name, "Support Triage");
    assert_eq!(standing.fleet_status, "active");
    assert!(standing.fleet_is_active());
    assert_eq!(
        standing.reply,
        Some((Provider::Slack.id().to_owned(), THREAD.to_owned()))
    );

    // Reply message folds restriction + scrubber metadata into message_preflight.sql:
    // message() drops 3 -> 2 SQL / 3 -> 2 acquires; message_for_standing() drops 2 -> 1 SQL / 2 -> 1 acquire.
    let acq_before = stage.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let interim = plane
        .message(
            &stage.runner,
            run_id.clone(),
            &message_req(fence, "checking now", None),
            None,
        )
        .await
        .expect("reply message prepares");
    let ran = window.close().await;
    assert_eq!(interim.provider, Provider::Slack);
    assert_eq!(interim.destination, THREAD);
    assert_eq!(interim.text, "checking now");
    assert_eq!(
        (
            stage.fixtures.database.acquires() - acq_before,
            ran.total(),
            ran.calls_containing("http_egress"),
        ),
        (2, 2, 0),
        "{:?}",
        ran.statements()
    );

    let acq_before = stage.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let direct = plane
        .message_for_standing(&standing, &message_req(fence, "direct reply", None), None)
        .await
        .expect("direct reply prepares");
    let ran = window.close().await;
    assert_eq!(direct.text, "direct reply");
    assert_eq!(
        (stage.fixtures.database.acquires() - acq_before, ran.total()),
        (1, 1),
        "{:?}",
        ran.statements()
    );

    assert_sender_and_masked_cost(&stage, &owner, &plane, &standing).await;
    assert_archived_refusals(&stage, &plane, run_id, fence).await;

    owner.close().await;
    stage.fixtures.cleanup().await;
}

async fn seed_corrupt_slack_connection(held: &Held, plane: &RunService, tenant: &Uuid7) {
    let raw = serde_json::value::RawValue::from_string(r#"{"bot_token":"xoxb-test"}"#.to_owned())
        .expect("json");
    plane
        .vault
        .tenant_upsert(
            tenant,
            Provider::Slack.grant_key(),
            &SecretBody::parse(&raw, Kind::Connection).expect("connection"),
            held.now,
        )
        .await
        .expect("seed slack connection");
    sqlx::query(
        "UPDATE vault.tenant_secrets SET secret_tag = E'\\\\x00'::bytea \
          WHERE tenant_id = $1 AND key_name = $2",
    )
    .bind(tenant)
    .bind(Provider::Slack.grant_key())
    .execute(&mut *held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("corrupt tag to prove zero decrypt");
}

async fn assert_wrong_kind_refused(
    held: &Held,
    plane: &RunService,
    tenant: &Uuid7,
    run_id: Uuid7,
    fence: u64,
    target: &ChannelTarget,
) {
    let wrong_kind_raw = serde_json::value::RawValue::from_string(
        r#"{"token":"xoxb-wrong","host":"slack.com"}"#.to_owned(),
    )
    .expect("json");
    plane
        .vault
        .tenant_upsert(
            tenant,
            Provider::Slack.grant_key(),
            &SecretBody::parse(&wrong_kind_raw, Kind::CustomSecret).expect("custom secret"),
            held.now,
        )
        .await
        .expect("seed wrong kind");
    assert_eq!(
        plane
            .message(
                &held.runner,
                run_id,
                &message_req(fence, "hello", Some("#ops")),
                Some(target),
            )
            .await
            .expect_err("wrong kind refuses")
            .code(),
        error_code::FLEET_PROVIDER_NOT_CONNECTED
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_proactive_slack_message_skips_token_decrypt_and_checks_kind() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let held = held_in(fixtures).await;
    let plane = held.fixtures.plane();
    let run_id = held.issued.run_id.clone();
    let fence = held.fence.as_u64();
    let target = ChannelTarget::parse("#ops").expect("valid channel");

    let standing = plane
        .standing(&held.runner, run_id.clone(), fence)
        .await
        .expect("standing");
    let tenant = standing.tenant_id.clone();

    assert_wrong_kind_refused(&held, &plane, &tenant, run_id.clone(), fence, &target).await;
    seed_corrupt_slack_connection(&held, &plane, &tenant).await;

    let acq_before = held.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let prepared = plane
        .message(
            &held.runner,
            run_id.clone(),
            &message_req(fence, "proactive ok", Some("#ops")),
            Some(&target),
        )
        .await
        .expect("proactive slack message must not decrypt bot token");
    let ran = window.close().await;
    assert_eq!(
        (prepared.provider, prepared.destination.as_str()),
        (Provider::Slack, "ops")
    );
    // Proactive Slack message folds restriction + connection check + scrubber into message_preflight.sql:
    // message(): 4 -> 2 SQL, 3 -> 2 acquires; message_for_standing(): 3 -> 1 SQL, 2 -> 1 acquire; 0 token decrypts.
    assert_eq!(
        (
            held.fixtures.database.acquires() - acq_before,
            ran.total(),
            ran.calls_containing("secret_ciphertext"),
            ran.calls_containing("http_egress"),
        ),
        (2, 2, 0, 0),
        "{:?}",
        ran.statements()
    );

    let acq_before = held.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let direct = plane
        .message_for_standing(
            &standing,
            &message_req(fence, "proactive direct", Some("#ops")),
            Some(&target),
        )
        .await
        .expect("proactive message_for_standing");
    let ran = window.close().await;
    assert_eq!(direct.destination, "ops");
    assert_eq!(
        (
            held.fixtures.database.acquires() - acq_before,
            ran.total(),
            ran.calls_containing("secret_ciphertext"),
        ),
        (1, 1, 0),
        "{:?}",
        ran.statements()
    );

    // Distinct-vault-pool fallback (`!uses_pool`) still succeeds, refuses unconnected, and refuses restricted.
    assert_distinct_vault_pool_fallback(&held, &standing, &target).await;

    let id_target = ChannelTarget::parse("C01234567").expect("valid id");
    let by_id = plane
        .message(
            &held.runner,
            run_id.clone(),
            &message_req(fence, "proactive id", Some("C01234567")),
            Some(&id_target),
        )
        .await
        .expect("channel id succeeds");
    assert_eq!(by_id.destination, "C01234567");

    assert_restricted_slack_refusals(&held, &plane, &standing, run_id, fence, &target).await;
    owner.close().await;
    held.fixtures.cleanup().await;
}

async fn distinct_vault_plane(held: &Held) -> (RunService, afd_db::Db) {
    let separate_db = held.fixtures.open(DbRole::Api).await;
    let kek = std::sync::Arc::new(
        af_crypto::secret::Kek::from_hex(crate::report_seed::FIXTURE_KEK_HEX).expect("fixture kek"),
    );
    let split = RunService {
        durable_task_reports: None,
        vault: afd_vault::Vault::new(separate_db.clone(), kek, af_crypto::entropy::Entropy::new()),
        ..held.fixtures.plane()
    };
    (split, separate_db)
}

async fn assert_restricted_slack_refusals(
    held: &Held,
    plane: &RunService,
    standing: &Standing,
    run_id: Uuid7,
    fence: u64,
    target: &ChannelTarget,
) {
    held.fixtures
        .restrict_vault(&standing.fleet_id, Provider::Slack.grant_key())
        .await;
    assert_eq!(
        plane
            .message(
                &held.runner,
                run_id,
                &message_req(fence, "blocked", Some("#ops")),
                Some(target),
            )
            .await
            .expect_err("restricted slack refuses")
            .code(),
        error_code::ACCESS_RESTRICTED
    );

    let (split, separate_db) = distinct_vault_plane(held).await;
    assert_eq!(
        split
            .message_for_standing(
                standing,
                &message_req(fence, "blocked split", Some("#ops")),
                Some(target),
            )
            .await
            .expect_err("restricted split refuses")
            .code(),
        error_code::ACCESS_RESTRICTED
    );
    drop(split);
    separate_db.close().await;
}

async fn assert_distinct_vault_pool_fallback(
    held: &Held,
    standing: &Standing,
    target: &ChannelTarget,
) {
    let (split, separate_db) = distinct_vault_plane(held).await;
    let fence = held.fence.as_u64();
    let ok = split
        .message_for_standing(
            standing,
            &message_req(fence, "split proactive", Some("#ops")),
            Some(target),
        )
        .await
        .expect("split proactive succeeds");
    assert_eq!(ok.destination, "ops");

    // Distinct-vault-pool reply (check_connection = false) also succeeds cleanly.
    let mut reply_standing = standing.clone();
    reply_standing.reply = Some((Provider::Slack.id().to_owned(), THREAD.to_owned()));
    let reply_ok = split
        .message_for_standing(
            &reply_standing,
            &message_req(fence, "split reply", None),
            None,
        )
        .await
        .expect("split reply succeeds");
    assert_eq!(reply_ok.destination, THREAD);

    // Unconnected tenant on distinct-vault-pool refuses ProviderNotConnected.
    let mut unconnected = standing.clone();
    unconnected.tenant_id = afd_db::test_util::mint_id();
    assert_eq!(
        split
            .message_for_standing(
                &unconnected,
                &message_req(fence, "split unconnected", Some("#ops")),
                Some(target),
            )
            .await
            .expect_err("split unconnected refuses")
            .code(),
        error_code::FLEET_PROVIDER_NOT_CONNECTED
    );
    drop(split);
    separate_db.close().await;
}
