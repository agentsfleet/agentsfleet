//! Fresh vs resumed `task_source` derivation and Slack person allowlist proofs.

use af_core::id::Uuid7;
use af_wire::turn::TurnKind;
use afd_admin::test_util::DecisionModelFixture;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window};
use afd_db::test_util::{UserSeed, mint_id};
use afd_turns::{IncomingTurn, Key, Producer};
use serde_json::json;

use super::super::chat::{Chat, Issued};
use super::super::decision;
use super::{seed_continuation_turn, with_fleet_run};
use crate::recovery_seed::{incoming_turn, ledger};
use crate::report_seed::SLICE;
use crate::support::Fixtures;

async fn seed_slack_person_link(chat: &Chat, team_id: &str, external_user_id: &str) {
    let tenant = chat.fixtures.tenant_of(&chat.workspace).await;
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    let install_id = mint_id();
    let user_id = mint_id();
    let subject = format!("slack-person-{}", user_id.as_str());
    let email = format!("slack-{}@example.test", user_id.as_str());
    UserSeed::new(&user_id, &tenant, &subject, &email)
        .insert(&mut *conn)
        .await
        .expect("workspace tenant user");
    sqlx::query(
        "INSERT INTO app.connections \
         (id, provider, external_account_id, tenant_id, created_at, updated_at) \
         VALUES ($1, 'slack', $2, $3, now(), now())",
    )
    .bind(&install_id)
    .bind(team_id)
    .bind(&tenant)
    .execute(&mut *conn)
    .await
    .expect("slack install");
    sqlx::query(
        "INSERT INTO app.person_links \
         (tenant_id, connection_id, team_id, external_user_id, user_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, now(), now())",
    )
    .bind(&tenant)
    .bind(&install_id)
    .bind(team_id)
    .bind(external_user_id)
    .bind(&user_id)
    .execute(&mut *conn)
    .await
    .expect("slack person link");
}

async fn verify_fresh_steer_task_source(
    chat: &Chat,
    owner: &afd_db::Db,
    plane: &afd_fleet::run::RunService,
    turns: &afd_turns::Turns,
) -> (Uuid7, usize) {
    let steer_msg = "deploy release 42";
    let steer = turns
        .admit(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated("fresh-steer-1"),
            actor: "steer:user_abc",
            event_type: TurnKind::Chat,
            request_json: &json!({ "message": steer_msg }).to_string(),
            ..incoming_turn(&chat.fleet, &chat.workspace, "fresh-steer-1")
        })
        .await
        .expect("admit steer");
    let assigned = chat.assign(&chat.runner).await.expect("assign steer");
    assert!(assigned.opened.origin.resumes_turn_id.is_none());
    assert_eq!(assigned.opened.origin.producer.as_deref(), Some("steer"));

    let window = Window::open(owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE))
        .await
        .expect("issue steer")
        .expect("assigned");
    let ran = window.close().await;
    let src =
        with_fleet_run(&answer, |run| run.task_source).expect("fresh steer yields task_source");
    assert_eq!(src.turn_id, steer.stored.id.as_str());
    assert_eq!(src.bytes, steer_msg.len());
    assert!(
        !ran.statements()
            .iter()
            .any(|(sql, _)| sql.contains("WITH RECURSIVE lineage AS")),
        "fresh turn must never run select_origin_turn.sql: {:?}",
        ran.statements()
    );
    chat.answer(
        &chat.runner,
        &Issued::from_answer(&answer),
        "done",
        chat.fixtures.after(SLICE * 2),
    )
    .await;
    (steer.stored.id, steer_msg.len())
}

async fn verify_unlinked_slack_mention(
    chat: &Chat,
    plane: &afd_fleet::run::RunService,
    turns: &afd_turns::Turns,
    mention_body: &str,
) {
    let _unlinked = turns
        .admit(IncomingTurn {
            producer: Producer::SlackMention,
            key: Key::Repeated("slack-unlinked-1"),
            actor: "slack:T0001:U0001",
            event_type: TurnKind::Chat,
            request_json: mention_body,
            ..incoming_turn(&chat.fleet, &chat.workspace, "slack-unlinked-1")
        })
        .await
        .expect("admit unlinked slack");
    let assigned = chat.assign(&chat.runner).await.expect("assign unlinked");
    assert!(!assigned.opened.origin.slack_person_allowed);
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 3))
        .await
        .expect("issue unlinked")
        .expect("assigned");
    assert!(
        with_fleet_run(&answer, |run| run.task_source).is_none(),
        "unlinked Slack mention must not yield task_source"
    );
    chat.answer(
        &chat.runner,
        &Issued::from_answer(&answer),
        "ok",
        chat.fixtures.after(SLICE * 4),
    )
    .await;
}

async fn verify_linked_slack_mention(
    chat: &Chat,
    plane: &afd_fleet::run::RunService,
    turns: &afd_turns::Turns,
    mention_body: &str,
) {
    seed_slack_person_link(chat, "T0001", "U0001").await;
    let linked = turns
        .admit(IncomingTurn {
            producer: Producer::SlackMention,
            key: Key::Repeated("slack-linked-1"),
            actor: "slack:T0001:U0001",
            event_type: TurnKind::Chat,
            request_json: mention_body,
            ..incoming_turn(&chat.fleet, &chat.workspace, "slack-linked-1")
        })
        .await
        .expect("admit linked slack");
    let assigned = chat.assign(&chat.runner).await.expect("assign linked");
    assert!(assigned.opened.origin.slack_person_allowed);
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 5))
        .await
        .expect("issue linked")
        .expect("assigned");
    let slack_src = with_fleet_run(&answer, |run| run.task_source)
        .expect("linked Slack mention yields task_source");
    assert_eq!(slack_src.turn_id, linked.stored.id.as_str());
    assert_eq!(slack_src.bytes, "run migrations".len());
    chat.answer(
        &chat.runner,
        &Issued::from_answer(&answer),
        "ok",
        chat.fixtures.after(SLICE * 6),
    )
    .await;
}

async fn verify_resumed_continuation_task_source(
    chat: &Chat,
    owner: &afd_db::Db,
    plane: &afd_fleet::run::RunService,
    root_turn_id: &Uuid7,
    expected_bytes: usize,
) {
    let cont_id = seed_continuation_turn(chat, root_turn_id).await;
    let assigned = chat
        .assign(&chat.runner)
        .await
        .expect("assign continuation");
    assert_eq!(assigned.turn_id, cont_id);
    assert_eq!(
        assigned.opened.origin.resumes_turn_id,
        Some(root_turn_id.clone())
    );

    let window = Window::open(owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 7))
        .await
        .expect("issue continuation")
        .expect("assigned");
    let ran = window.close().await;
    let resumed_src = with_fleet_run(&answer, |run| run.task_source)
        .expect("resumed continuation resolves root steer task_source");
    assert_eq!(resumed_src.turn_id, root_turn_id.as_str());
    assert_eq!(resumed_src.bytes, expected_bytes);
    assert!(
        !ran.statements()
            .iter()
            .any(|(sql, _)| sql.contains("WITH RECURSIVE lineage AS")),
        "resumed continuation should resolve origin inside assignment_context.sql: {:?}",
        ran.statements()
    );
}

/// Fresh turns (`resumes_turn_id IS NULL`) derive `task_source` directly in Rust with
/// 0 `select_origin_turn` queries (including Slack person allowlist checks), while
/// resumed continuations (`resumes_turn_id IS NOT NULL`) resolve the root turn inside
/// the folded `assignment_context.sql` query.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_fresh_vs_resumed_task_source_and_slack_allowlist() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;

    let model = DecisionModelFixture::create(&chat.fixtures.database)
        .await
        .expect("decision model");
    decision::select(&chat.fixtures, &chat.runner, Some(&model.model.id)).await;

    let turns = ledger(&chat.fixtures);
    let plane = chat.fixtures.plane();
    let (steer_id, steer_bytes) = Box::pin(verify_fresh_steer_task_source(
        &chat, &owner, &plane, &turns,
    ))
    .await;

    let mention_body = json!({
        "message": "[Slack #ops] <@U0001>: run migrations",
        "human_message": "run migrations",
    })
    .to_string();
    verify_unlinked_slack_mention(&chat, &plane, &turns, &mention_body).await;
    verify_linked_slack_mention(&chat, &plane, &turns, &mention_body).await;
    verify_resumed_continuation_task_source(&chat, &owner, &plane, &steer_id, steer_bytes).await;

    decision::select(&chat.fixtures, &chat.runner, None).await;
    model.finish().await.expect("cleanup decision model");
    owner.close().await;
    chat.fixtures.cleanup().await;
}
