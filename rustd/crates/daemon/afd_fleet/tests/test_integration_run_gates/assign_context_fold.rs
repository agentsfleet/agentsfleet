//! Live Postgres parity, degradation, and query-folding proofs for `assignment_context.sql`
//! and fresh vs resumed `task_source` derivation.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_context::Checkpoint;
use af_core::id::Uuid7;
use af_core::turn::status;
use af_crypto::entropy::Entropy;
use af_wire::context::{CHAT_ESTIMATOR, fixed_chat_prompt};
use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::run::TaggedRun;
use af_wire::turn::TurnKind;
use afd_admin::test_util::DecisionModelFixture;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window};
use afd_db::test_util::{TurnFacts, TurnSeed, UserSeed, mint_id};
use afd_fleet::run::history::{CallRow, Conversations, FinishedTurn, Thread};
use afd_turns::view::Cursor;
use afd_turns::{IncomingTurn, Key, Producer};
use serde_json::json;

use super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP, Issued};
use super::decision;
use crate::recovery_seed::{incoming_turn, ledger};
use crate::report_seed::SLICE;
use crate::seed::ACTOR;
use crate::support::Fixtures;

fn with_fleet_run<R>(
    answer: &serde_json::Value,
    check: impl FnOnce(af_wire::run::RunPayload<'_>) -> R,
) -> R {
    let body = answer.to_string();
    let TaggedRun::Fleet(run) =
        serde_json::from_str::<TaggedRun<'_>>(&body).expect("fleet run payload");
    check(*run)
}

fn matching_checkpoint_json(chat: &Chat, probe: &Issued, covered: u64) -> serde_json::Value {
    let measured = serde_json::to_vec(&(
        CHAT_ESTIMATOR,
        probe.context_model.as_str(),
        probe.inference.as_ref(),
        probe.model_context_tokens,
    ))
    .expect("serialize model identity");
    json!({
        "format_version": 1,
        "identity": {
            "scope": afd_turns::context::fleet_identity(&chat.fleet),
            "model": af_core::etag::sha256_hex(&measured),
            "pinned": af_core::etag::sha256_hex(fixed_chat_prompt(&probe.fleet_name).as_bytes()),
        },
        "generation": 1,
        "covered_through": covered,
        "source_digest": "a".repeat(64),
        "summary": {
            "goal": "folded compaction summary",
            "constraints": [],
            "decisions": [],
            "completed": [],
            "remaining": [],
            "references": [],
        },
    })
}

async fn seed_done_turn_with_call(
    chat: &Chat,
    message: &str,
    answer: &str,
    tool: &str,
    at: jiff::Timestamp,
) -> (Uuid7, i64) {
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    let turn_id = mint_id();
    let request = json!({ "message": message }).to_string();
    TurnSeed::new(
        &chat.fleet,
        &chat.workspace,
        &turn_id,
        TurnFacts {
            actor: ACTOR,
            event_type: TurnKind::Chat.as_str(),
            status: status::PROCESSED,
        },
    )
    .request_json(&request)
    .answer_text(answer)
    .at(at)
    .insert(&mut *conn)
    .await
    .expect("insert done turn");
    let seq: i64 = sqlx::query_scalar("SELECT sequence FROM loops.done_turns WHERE id = $1")
        .bind(&turn_id)
        .fetch_one(&mut *conn)
        .await
        .expect("done turn sequence");
    let at_sqlx = jiff_sqlx::Timestamp::from(at);
    sqlx::query(
        "INSERT INTO loops.items \
         (id, workspace_id, fleet_id, thread_id, run_id, turn_id, fencing_token, sequence, \
          kind, tool, status, arguments, truncated_arguments, output, output_line_count, \
          truncated, created_at, updated_at) \
         VALUES ($1, $2, $3, $3, NULL, $4, 1, 1, 'tool_call', $5, 'succeeded', \
                 '{\"cmd\":\"echo ok\"}'::jsonb, false, 'ok', 1, false, $6, $6)",
    )
    .bind(mint_id())
    .bind(&chat.workspace)
    .bind(&chat.fleet)
    .bind(&turn_id)
    .bind(tool)
    .bind(at_sqlx)
    .execute(&mut *conn)
    .await
    .expect("insert tool call item");
    (turn_id, seq)
}

async fn seed_share_overlay(chat: &Chat, child_id: &str, branch: &str) {
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    let body = json!({
        "message": "subagent finished",
        "share_overlay": {
            "child_lane_id": child_id,
            "role": "worker",
            "branch": branch,
            "checkpoint_id": null,
            "diff_patch": "--- a/x\n+++ b/x\n+hello\n",
        }
    });
    sqlx::query(
        "INSERT INTO loops.active_turns \
         (id, thread_id, fleet_id, workspace_id, kind, actor, status, request_json, \
          created_at, updated_at) \
         VALUES ($1, $2, $2, $3, $4, 'subagent:worker', 'queued', $5, now(), now())",
    )
    .bind(mint_id())
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(TurnKind::SubagentMsg.as_str())
    .bind(body)
    .execute(&mut *conn)
    .await
    .expect("insert share overlay row");
}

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

fn set_json_field(doc: &mut serde_json::Value, key: &str, value: serde_json::Value) {
    doc.as_object_mut()
        .expect("json object")
        .insert(key.to_owned(), value);
}

fn assert_folded_all_branches(answer: &serde_json::Value) {
    with_fleet_run(answer, |run| {
        let comp = run.compaction.expect("compaction delivered");
        assert_eq!(comp.resource_version, 1);
        let parsed: Checkpoint = serde_json::from_value(comp.checkpoint.expect("checkpoint json"))
            .expect("valid checkpoint");
        assert_eq!(parsed.summary.goal, "folded compaction summary");

        let hist: Vec<(&str, Vec<&str>)> = run
            .history
            .iter()
            .map(|t| {
                (
                    t.message.as_ref(),
                    t.calls.iter().map(|c| c.tool.as_ref()).collect(),
                )
            })
            .collect();
        assert_eq!(
            hist,
            vec![
                ("after-3", vec!["tool-after-3"]),
                ("after-4", vec!["tool-after-4"]),
            ],
            "only post-watermark turns with their exact tool calls should load"
        );

        let mem = run.memory.expect("memory window");
        assert_eq!(
            mem.memory.first().map(|m| m.key.as_ref()),
            Some("folded-key")
        );
        let overlay = run.share_overlays.first().expect("share overlay delivered");
        assert_eq!(overlay.child_lane_id.as_ref(), "child-1");
        assert_eq!(overlay.branch.as_ref(), "agentsfleet/subagent/child-1");
    });
}

/// A follow-up chat turn with matching compaction, post-watermark history + tool calls,
/// own + shared memory, and a pending `share` overlay executes **1 folded SQL statement**
/// and delivers exact parity across every field.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_folds_compaction_history_calls_memory_and_overlays() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;

    // Probe run to capture the exact compaction model/pinned identity and seed memory.
    chat.ask(TurnKind::Chat, "probe", chat.fixtures.enrolled_at())
        .await;
    let probe = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &probe,
        "probed",
        vec![MemoryDelta {
            key: Cow::Borrowed("folded-key"),
            content: Cow::Borrowed("folded-value"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        }],
        chat.fixtures.after(SLICE),
    )
    .await;

    // Seed two pre-watermark turns and two post-watermark turns (each with a tool call).
    let mut seq2 = 0_i64;
    for (idx, label) in ["before-1", "before-2", "after-3", "after-4"]
        .into_iter()
        .enumerate()
    {
        let offset = Duration::from_secs(20 + u64::try_from(idx).expect("small idx"));
        let (_, seq) = seed_done_turn_with_call(
            &chat,
            label,
            &format!("ans-{}", idx + 1),
            &format!("tool-{label}"),
            chat.fixtures.after(offset),
        )
        .await;
        if idx == 1 {
            seq2 = seq;
        }
    }

    let doc = matching_checkpoint_json(&chat, &probe, u64::try_from(seq2).expect("pos"));
    let saved_at = jiff_sqlx::Timestamp::from(chat.fixtures.after(Duration::from_secs(25)));
    sqlx::query(
        "INSERT INTO loops.compactions \
         (thread_id, resource_version, document, created_at, updated_at) \
         VALUES ($1, 1, $2, $3, $3)",
    )
    .bind(&chat.fleet)
    .bind(&doc)
    .bind(saved_at)
    .execute(&mut *chat.fixtures.database.acquire().await.expect("conn"))
    .await
    .expect("seed compaction");

    let next_id = chat
        .ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    seed_share_overlay(&chat, "child-1", "agentsfleet/subagent/child-1").await;

    let assigned = chat.assign(&chat.runner).await.expect("assign follow-up");
    assert_eq!(assigned.turn_id, next_id);

    let plane = chat.fixtures.plane();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("issue")
        .expect("assigned");
    let ran = window.close().await;

    assert_folded_all_branches(&answer);

    // Exactly 1 folded `assignment_context.sql` execution; 0 solo fallback queries.
    let folded_calls: u64 = ran
        .statements()
        .iter()
        .filter(|(sql, _)| {
            sql.contains("loops.compactions")
                && sql.contains("loops.done_turns")
                && sql.contains("loops.items")
                && sql.contains("memory.window")
                && sql.contains("share_overlay")
        })
        .map(|(_, calls)| *calls)
        .sum();
    assert_eq!(folded_calls, 1, "{:?}", ran.statements());

    owner.close().await;
    chat.fixtures.cleanup().await;
}

/// Corrupt `covered_through` JSONB never crashes SQL (`'^[0-9]{1,18}$'` cast guard), and
/// a row whose watermark SQL applied but Rust's `Checkpoint::validate_document()` rejects
/// cleanly re-reads full uncompacted history.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_handles_corrupt_compaction_and_validation_mismatch() {
    let fixtures = Fixtures::create_isolated().await;
    let chat = Chat::open_in(fixtures).await;

    chat.ask(TurnKind::Chat, "probe", chat.fixtures.enrolled_at())
        .await;
    let probe = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer(&chat.runner, &probe, "probed", chat.fixtures.after(SLICE))
        .await;

    let (_, seq1) = seed_done_turn_with_call(
        &chat,
        "turn-1",
        "ans-1",
        "tool-1",
        chat.fixtures.after(Duration::from_secs(20)),
    )
    .await;
    let (_, _) = seed_done_turn_with_call(
        &chat,
        "turn-2",
        "ans-2",
        "tool-2",
        chat.fixtures.after(Duration::from_secs(21)),
    )
    .await;

    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    let saved_at = jiff_sqlx::Timestamp::from(chat.fixtures.after(Duration::from_secs(25)));

    // Case A: Non-numeric `covered_through` must not crash SQL; falls back cleanly to full history.
    let mut corrupt_cast = matching_checkpoint_json(&chat, &probe, 1);
    set_json_field(&mut corrupt_cast, "covered_through", json!("not-a-bigint"));
    sqlx::query(
        "INSERT INTO loops.compactions \
         (thread_id, resource_version, document, created_at, updated_at) \
         VALUES ($1, 1, $2, $3, $3)",
    )
    .bind(&chat.fleet)
    .bind(&corrupt_cast)
    .bind(saved_at)
    .execute(&mut *conn)
    .await
    .expect("seed non-numeric covered_through");

    chat.ask(
        TurnKind::Chat,
        "after-cast",
        chat.fixtures.after(ASKED_LATER),
    )
    .await;
    let after_cast = chat.run(&chat.runner, chat.fixtures.after(SLICE * 2)).await;
    assert!(after_cast.compaction.is_none());
    let msgs_a: Vec<&str> = after_cast.history.iter().map(|(m, _)| m.as_str()).collect();
    assert!(
        msgs_a.contains(&"turn-1") && msgs_a.contains(&"turn-2"),
        "{msgs_a:?}"
    );
    chat.answer(
        &chat.runner,
        &after_cast,
        "ok",
        chat.fixtures.after(SLICE * 3),
    )
    .await;

    // Case B: Valid numeric `covered_through` + matching identity so SQL applies `sequence > seq1`,
    // BUT invalid `source_digest` fails Rust's `Checkpoint::validate_document()`, forcing a
    // clean re-read of uncompacted history (`compaction_watermark != after_sequence`).
    let mut invalid_digest =
        matching_checkpoint_json(&chat, &probe, u64::try_from(seq1).expect("pos"));
    set_json_field(&mut invalid_digest, "source_digest", json!("not-64-hex"));
    sqlx::query("UPDATE loops.compactions SET document = $2 WHERE thread_id = $1")
        .bind(&chat.fleet)
        .bind(&invalid_digest)
        .execute(&mut *conn)
        .await
        .expect("seed invalid digest");

    chat.ask(
        TurnKind::Chat,
        "after-invalid-digest",
        chat.fixtures.after(ASKED_LATER * 2),
    )
    .await;
    let after_invalid = chat.run(&chat.runner, chat.fixtures.after(SLICE * 4)).await;
    assert!(after_invalid.compaction.is_none());
    let msgs_b: Vec<&str> = after_invalid
        .history
        .iter()
        .map(|(m, _)| m.as_str())
        .collect();
    assert!(
        msgs_b.contains(&"turn-1") && msgs_b.contains(&"turn-2"),
        "validation mismatch must recover pre-watermark turn-1: {msgs_b:?}"
    );

    chat.fixtures.cleanup().await;
}

/// When Page 1 fills `page_turns` and stays under `MESSAGE_BYTES_MAX`, `finish_first_page_on`
/// seamlessly walks Page 2+ and preserves exact oldest-first turn and tool-call order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_continues_multipage_history_from_folded_page_one() {
    let fixtures = Fixtures::create_isolated().await;
    let chat = Chat::open_in(fixtures).await;

    for idx in 1_u64..=5 {
        let _ = seed_done_turn_with_call(
            &chat,
            &format!("page-turn-{idx}"),
            &format!("page-ans-{idx}"),
            &format!("page-tool-{idx}"),
            chat.fixtures.after(Duration::from_secs(idx)),
        )
        .await;
    }

    chat.ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign");
    let mut plane = chat.fixtures.plane();
    plane.thread = Arc::new(Conversations::new(chat.fixtures.database.clone()).with_page_turns(2));

    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE))
        .await
        .expect("issue")
        .expect("assigned");
    with_fleet_run(&answer, |run| {
        let got: Vec<(&str, Vec<&str>)> = run
            .history
            .iter()
            .map(|t| {
                (
                    t.message.as_ref(),
                    t.calls.iter().map(|c| c.tool.as_ref()).collect(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("page-turn-1", vec!["page-tool-1"]),
                ("page-turn-2", vec!["page-tool-2"]),
                ("page-turn-3", vec!["page-tool-3"]),
                ("page-turn-4", vec!["page-tool-4"]),
                ("page-turn-5", vec!["page-tool-5"]),
            ]
        );
    });

    chat.fixtures.cleanup().await;
}

async fn verify_slack_fresh_task_source(
    chat: &Chat,
    plane: &afd_fleet::run::RunService,
    turns: &afd_turns::Turns,
) {
    let mention_body = json!({
        "message": "[Slack #ops] <@U0001>: run migrations",
        "human_message": "run migrations",
    })
    .to_string();
    let _unlinked = turns
        .admit(IncomingTurn {
            producer: Producer::SlackMention,
            key: Key::Repeated("slack-unlinked-1"),
            actor: "slack:T0001:U0001",
            event_type: TurnKind::Chat,
            request_json: &mention_body,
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

    seed_slack_person_link(chat, "T0001", "U0001").await;
    let linked = turns
        .admit(IncomingTurn {
            producer: Producer::SlackMention,
            key: Key::Repeated("slack-linked-1"),
            actor: "slack:T0001:U0001",
            event_type: TurnKind::Chat,
            request_json: &mention_body,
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
    let cont_id = mint_id();
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO loops.active_turns \
         (id, thread_id, fleet_id, workspace_id, kind, actor, status, producer, payload_digest, \
          request_json, resumes_turn_id, created_at, updated_at) \
         VALUES ($1, $2, $2, $3, 'continuation', 'approval:user_abc', 'queued', $4, 'digest', \
                 '{\"message\":\"approved\"}'::jsonb, $5, now(), now())",
    )
    .bind(&cont_id)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(Producer::QuestionAnswer.as_str())
    .bind(root_turn_id)
    .execute(&mut *conn)
    .await
    .expect("insert continuation");
    sqlx::query("UPDATE loops.threads SET ready_at = now(), updated_at = now() WHERE id = $1")
        .bind(&chat.fleet)
        .execute(&mut *conn)
        .await
        .expect("mark lane ready");
    drop(conn);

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

    // Case A: Fresh human steer turn (`resumes_turn_id IS NULL`) -> 0 origin SQL.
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

    let window = Window::open(&owner).await;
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

    // Case B: Fresh Slack mention allowlist before and after linking person.
    verify_slack_fresh_task_source(&chat, &plane, &turns).await;

    // Case C: Resumed continuation resolves root turn inside `assignment_context.sql`.
    verify_resumed_continuation_task_source(
        &chat,
        &owner,
        &plane,
        &steer.stored.id,
        steer_msg.len(),
    )
    .await;

    decision::select(&chat.fixtures, &chat.runner, None).await;
    model.finish().await.expect("cleanup decision model");
    owner.close().await;
    chat.fixtures.cleanup().await;
}

/// Distinct memory pool (`!memories.uses_pool`) and custom `Thread` fake
/// (`page_turns_for_pool == None`) skip those branches in `assignment_context.sql`,
/// release `ContextConn` (`RULE CNX`), and serve both cleanly off-pool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_distinct_memory_pool_and_custom_thread_fallback() {
    #[derive(Debug)]
    struct CustomThread {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl Thread for CustomThread {
        async fn finished_before(
            &self,
            _workspace: &Uuid7,
            _fleet: &Uuid7,
            _at: &Cursor,
            _after_sequence: Option<i64>,
            _limit: i64,
        ) -> afd_fleet::Result<Vec<FinishedTurn>> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Ok(vec![FinishedTurn {
                turn_id: mint_id(),
                created_at: af_core::clock::now(),
                sequence: 1,
                actor: ACTOR.to_owned(),
                kind: TurnKind::Chat.as_str().to_owned(),
                status: status::PROCESSED.to_owned(),
                failure_reason: None,
                request_json: r#"{"message":"from-custom-thread"}"#.to_owned(),
                answer_text: Some("custom-answer".to_owned()),
                durable_task_id: None,
                task_title: None,
            }])
        }

        async fn calls_of_turns(
            &self,
            _workspace: &Uuid7,
            _fleet: &Uuid7,
            _turns: &[Uuid7],
            _max_bytes: usize,
        ) -> afd_fleet::Result<Vec<CallRow>> {
            Ok(Vec::new())
        }

        fn page_turns(&self) -> i64 {
            10
        }
    }

    let fixtures = Fixtures::create_isolated().await;
    let memory_db = fixtures.open(DbRole::Api).await;
    let chat = Chat::open_in(fixtures).await;

    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        vec![MemoryDelta {
            key: Cow::Borrowed("off-pool-key"),
            content: Cow::Borrowed("off-pool-value"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        }],
        chat.fixtures.after(SLICE),
    )
    .await;

    chat.ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign");

    let calls = Arc::new(AtomicUsize::new(0));
    let mut plane = chat.fixtures.plane();
    plane.memories = afd_memory::Memories::new(memory_db.clone(), Entropy::new());
    plane.thread = Arc::new(CustomThread {
        calls: Arc::clone(&calls),
    });
    assert!(!plane.memories.uses_pool(&chat.fixtures.database));

    let mem_acquires_before = memory_db.acquires();
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("issue")
        .expect("assigned");
    let mem_acquires = memory_db.acquires() - mem_acquires_before;

    with_fleet_run(&answer, |run| {
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            run.history.first().map(|t| t.message.as_ref()),
            Some("from-custom-thread")
        );
        let mem = run.memory.expect("distinct memory pool served window");
        assert_eq!(
            mem.memory.first().map(|m| m.key.as_ref()),
            Some("off-pool-key")
        );
    });
    assert!(
        mem_acquires >= 1,
        "distinct memory pool must serve off-pool fallback (acquires={mem_acquires})"
    );

    memory_db.close().await;
    chat.fixtures.cleanup().await;
}

async fn verify_resumed_origin_fallback(chat: &Chat, root_turn_id: &Uuid7, expected_bytes: usize) {
    let model = DecisionModelFixture::create(&chat.fixtures.database)
        .await
        .expect("decision model");
    decision::select(&chat.fixtures, &chat.runner, Some(&model.model.id)).await;

    let cont_id = mint_id();
    let mut conn = chat.fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO loops.active_turns \
         (id, thread_id, fleet_id, workspace_id, kind, actor, status, producer, payload_digest, \
          request_json, resumes_turn_id, created_at, updated_at) \
         VALUES ($1, $2, $2, $3, 'continuation', 'approval:user_abc', 'queued', $4, 'digest', \
                 '{\"message\":\"approved\"}'::jsonb, $5, now(), now())",
    )
    .bind(&cont_id)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(Producer::QuestionAnswer.as_str())
    .bind(root_turn_id)
    .execute(&mut *conn)
    .await
    .expect("insert continuation for fallback");
    sqlx::query("UPDATE loops.threads SET ready_at = now(), updated_at = now() WHERE id = $1")
        .bind(&chat.fleet)
        .execute(&mut *conn)
        .await
        .expect("mark lane ready");
    drop(conn);

    let assigned = chat
        .assign(&chat.runner)
        .await
        .expect("assign continuation");
    assert_eq!(assigned.turn_id, cont_id);
    let answer = chat
        .fixtures
        .plane()
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 4))
        .await
        .expect("issue continuation survives broken memory.window")
        .expect("assigned");
    with_fleet_run(&answer, |run| {
        assert!(
            run.memory.is_none(),
            "broken memory.window degrades to None"
        );
        let src = run
            .task_source
            .expect("origin::load fallback still resolves root task_source");
        assert_eq!(src.turn_id, root_turn_id.as_str());
        assert_eq!(src.bytes, expected_bytes);
    });
    chat.answer(
        &chat.runner,
        &Issued::from_answer(&answer),
        "cont-done",
        chat.fixtures.after(SLICE * 5),
    )
    .await;

    decision::select(&chat.fixtures, &chat.runner, None).await;
    model.finish().await.expect("cleanup decision model");
}

async fn verify_compaction_revoke_fallback(
    chat: &Chat,
    owner: &afd_db::Db,
    distinct_mem_db: &afd_db::Db,
) {
    sqlx::query("GRANT EXECUTE ON FUNCTION memory.window(uuid, uuid, boolean) TO api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("restore memory.window");
    sqlx::query("REVOKE SELECT ON loops.compactions FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke compactions");

    let third_id = chat
        .ask(
            TurnKind::Chat,
            "after-compaction-revoke",
            chat.fixtures.after(ASKED_LATER * 2),
        )
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign");
    assert_eq!(assigned.turn_id, third_id);
    let mut distinct_plane = chat.fixtures.plane();
    distinct_plane.memories = afd_memory::Memories::new(distinct_mem_db.clone(), Entropy::new());
    let answer = distinct_plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 6))
        .await
        .expect("issue survives broken compactions")
        .expect("assigned");
    with_fleet_run(&answer, |run| {
        assert!(
            run.compaction.is_none(),
            "broken compactions degrades to None"
        );
        assert!(
            !run.history.is_empty(),
            "healthy history still loads through fallback"
        );
        assert!(
            run.memory.is_some(),
            "distinct memory pool still loads after fallback"
        );
    });
}

/// If the folded query fails on a live connection (e.g. one function or table loses
/// permission), `load_best_effort_fallback` isolates the fault so ONLY the broken
/// component degrades while every healthy best-effort component still loads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_degrades_only_broken_component_on_folded_query_error() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    let distinct_mem_db = fixtures.open(DbRole::Api).await;
    let chat = Chat::open_in(fixtures).await;

    let turns = ledger(&chat.fixtures);
    let root = turns
        .admit(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated("fallback-root-steer"),
            actor: "steer:user_abc",
            event_type: TurnKind::Chat,
            request_json: &json!({ "message": FIRST_MESSAGE }).to_string(),
            ..incoming_turn(&chat.fleet, &chat.workspace, "fallback-root-steer")
        })
        .await
        .expect("admit root steer");
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        vec![MemoryDelta {
            key: Cow::Borrowed("mem-key"),
            content: Cow::Borrowed("mem-value"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        }],
        chat.fixtures.after(SLICE),
    )
    .await;

    sqlx::query("REVOKE EXECUTE ON FUNCTION memory.window(uuid, uuid, boolean) FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke memory.window");

    chat.ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    seed_share_overlay(
        &chat,
        "child-fallback",
        "agentsfleet/subagent/child-fallback",
    )
    .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign");
    let answer = chat
        .fixtures
        .plane()
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("issue survives broken memory.window")
        .expect("assigned");
    with_fleet_run(&answer, |run| {
        assert!(
            run.memory.is_none(),
            "broken memory.window degrades to None"
        );
        assert!(run.compaction.is_some(), "healthy compaction still loads");
        assert_eq!(
            run.history.first().map(|t| t.message.as_ref()),
            Some(FIRST_MESSAGE),
            "healthy history still loads"
        );
        assert_eq!(
            run.share_overlays.len(),
            1,
            "healthy share overlays still load"
        );
    });

    chat.answer(
        &chat.runner,
        &Issued::from_answer(&answer),
        "recovered",
        chat.fixtures.after(SLICE * 3),
    )
    .await;
    sqlx::query("DELETE FROM loops.active_turns WHERE fleet_id = $1 AND kind = $2")
        .bind(&chat.fleet)
        .bind(TurnKind::SubagentMsg.as_str())
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("clear pending subagent overlay turn");

    // Resumed judged continuation while `memory.window` is revoked exercises `origin::load` fallback.
    Box::pin(verify_resumed_origin_fallback(
        &chat,
        &root.stored.id,
        FIRST_MESSAGE.len(),
    ))
    .await;
    verify_compaction_revoke_fallback(&chat, &owner, &distinct_mem_db).await;

    distinct_mem_db.close().await;
    owner.close().await;
    chat.fixtures.cleanup().await;
}

async fn seed_judged_unfinished_task(chat: &Chat, title: &str) -> Uuid7 {
    let task = mint_id();
    let item = mint_id();
    let tenant = chat.fixtures.tenant_of(&chat.workspace).await;
    let mut conn = chat.fixtures.database.acquire().await.expect("seed conn");
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("seed tx");
    sqlx::query(
        "INSERT INTO fleet.task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action, \
          durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $1, 0, repeat('a', 64), 'new_work', $5, now(), now())",
    )
    .bind(&item)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(mint_id())
    .bind(&task)
    .execute(&mut *tx)
    .await
    .expect("seed task item");
    sqlx::query(
        "INSERT INTO loops.threads \
         (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status, \
          fencing_token, run_expires_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, NULL, 'task', 'idle', 0, '-infinity'::timestamptz, now(), now()) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&task)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(&tenant)
    .execute(&mut *tx)
    .await
    .expect("seed task thread");
    sqlx::query(
        "INSERT INTO fleet.tasks \
         (id, fleet_id, workspace_id, tenant_id, originating_task_item_id, title, \
          objective, questions, goal_hash, target, status, resource_version, generation, \
          stop_generation, input_sequence, covered_input_sequence, commit_sequence, \
          confirmed_commit_sequence, used_model_nanos, used_running_nanos, used_runs, \
          used_commits, used_decision_calls, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, 'objective', '[]'::jsonb, repeat('b', 64), \
          '{\"kind\":\"api_only\"}'::jsonb, 'running', 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, \
          now(), now())",
    )
    .bind(&task)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(&tenant)
    .bind(&item)
    .bind(title)
    .execute(&mut *tx)
    .await
    .expect("seed unfinished task");
    tx.commit().await.expect("commit seeded unfinished task");
    task
}

async fn enable_judged_chat_runner(chat: &Chat) -> DecisionModelFixture {
    let model = DecisionModelFixture::create(&chat.fixtures.database)
        .await
        .expect("decision model");
    decision::select(&chat.fixtures, &chat.runner, Some(&model.model.id)).await;
    chat.fixtures
        .runners()
        .heartbeat(
            &chat.runner,
            &af_wire::runner::HeartbeatRequest {
                capability_report: Some(af_wire::runner::CapabilityReport {
                    durable_tasks_v1: true,
                    build_id: None,
                    engine: af_wire::runner::SandboxEngine::Firecracker,
                    isolation: af_wire::runner::Isolation::HardwareVm,
                    kvm: af_wire::runner::Kvm::Usable,
                    sandboxes_max: None,
                }),
                ..afd_runner::NO_REPORT
            },
            None,
            af_core::clock::now(),
        )
        .await
        .expect("task-capable heartbeat");
    model
}

/// Fault-injection proof for fail-closed unfinished-task loading on judged chat runs:
/// 1. Revoking `memory.window` falls back cleanly, degrades ONLY `memory` to `None`,
///    and STILL loads `unfinished_tasks`.
/// 2. Revoking `fleet.tasks` propagates `Err(INTERNAL_DB_QUERY)` (fail-closed)
///    instead of issuing a judged run with empty `unfinished_tasks`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_unfinished_tasks_fail_closed_and_survive_memory_revoke() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    let chat = Chat::open_in(fixtures).await;
    let model = enable_judged_chat_runner(&chat).await;
    let task_id = seed_judged_unfinished_task(&chat, "still-running").await;

    // Seed one completed turn + memory so fallback history/memory degradation are observable.
    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        vec![MemoryDelta {
            key: Cow::Borrowed("mem-key"),
            content: Cow::Borrowed("mem-val"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        }],
        chat.fixtures.after(SLICE),
    )
    .await;

    // Case 1: Revoking `memory.window` degrades only memory while still loading `unfinished_tasks`.
    sqlx::query("REVOKE EXECUTE ON FUNCTION memory.window(uuid, uuid, boolean) FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke memory.window");

    chat.ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign judged turn");
    assert!(assigned.opened.judged);
    let answer = chat
        .fixtures
        .plane()
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("judged issue survives broken memory.window")
        .expect("assigned");
    with_fleet_run(&answer, |run| {
        assert!(
            run.memory.is_none(),
            "broken memory.window degrades to None"
        );
        assert!(run.compaction.is_some(), "healthy compaction still loads");
        assert_eq!(run.unfinished_tasks.len(), 1);
        let task = run.unfinished_tasks.first().expect("unfinished task");
        assert_eq!(task.durable_task_id, task_id.as_str());
        assert_eq!(task.title, "still-running");
    });
    chat.answer(
        &chat.runner,
        &Issued::from_answer(&answer),
        "ok",
        chat.fixtures.after(SLICE * 3),
    )
    .await;

    // Case 2: Revoking `fleet.tasks` after assignment fails closed inside `assign_selected`.
    sqlx::query("GRANT EXECUTE ON FUNCTION memory.window(uuid, uuid, boolean) TO api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("restore memory.window");
    chat.ask(
        TurnKind::Chat,
        "after-tasks-revoke",
        chat.fixtures.after(ASKED_LATER * 2),
    )
    .await;
    let assigned = chat
        .assign(&chat.runner)
        .await
        .expect("assign second judged turn");
    assert!(assigned.opened.judged);
    sqlx::query("REVOKE SELECT ON fleet.tasks FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke fleet.tasks");
    let err = chat
        .fixtures
        .plane()
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 4))
        .await
        .expect_err("broken fleet.tasks MUST fail closed on judged chat run");
    assert_eq!(err.code(), af_core::error_code::INTERNAL_DB_QUERY);

    sqlx::query("GRANT SELECT ON fleet.tasks TO api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("restore fleet.tasks");
    decision::select(&chat.fixtures, &chat.runner, None).await;
    model.finish().await.expect("cleanup decision model");
    owner.close().await;
    chat.fixtures.cleanup().await;
}
