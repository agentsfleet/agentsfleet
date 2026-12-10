//! Live end-to-end proof across PostgreSQL 18, NATS, daemon, and two runners:
//! chat + durable-task lanes, real `SIGKILL` host-lease failover, stale late
//! report 409 rejection, incremental SSE parity, tenant HTTP `/turns` +
//! `/charges` parity, and exact credit-tranche billing settlement.
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "integration preconditions fail loudly"
)]

mod child;
mod seed;
mod verify;

use std::time::Duration;

use af_core::{error_code, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_stream::Transport;
use af_wire::protocol::StreamKind;
use afd_runner::Runners;
use agentsfleetd::supervisor::Supervisor;
use serde_json::{Value, json};

use crate::e2e::{Scenario, scenario_with_provider};
use crate::e2e_seed::scenario_enrolment;
use crate::e2e_seed_keys::seed_tenant_key;
use crate::integration_runner_stream::raw::Native;
use crate::integration_tenant_registry::{mint_tenant_token, provider_granting};
use crate::wire;

const RUNNER2_CHUNK: &str = "runner-2 finished chat";
const CHAT_ANSWER: &str = "chat completed after failover";
const TASK_ANSWER: &str = "task completed on runner 2";

struct AssignedPair {
    chat_run: String,
    chat_fence: u64,
    task_run: String,
    task_fence: u64,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_e2e_unified_lanes_host_lease_failover_and_tranche_billing() {
    let mut supervisor = Supervisor::new();
    let provider = provider_granting("fleet:read fleet:write billing:read").await;
    let scene = scenario_with_provider(&mut supervisor, Some(&provider)).await;
    let tenant_token = mint_tenant_token();
    seed_tenant_key(&scene.booted, &scene.tenant, &tenant_token, scene.seeded_at).await;
    let initial_balance = wallet_balance(&scene).await;
    let runner2_token = enroll_runner_two(&scene).await;
    let client = afd_identity::direct(Duration::from_secs(15))
        .build()
        .expect("tenant http client");
    let mut sse = verify::SseReader::open(&client, &scene, &tenant_token).await;

    // 1. Runner 1 claims chat lane in a real OS child process, streams SSE, then gets SIGKILLed.
    let killed = child::spawn_and_sigkill_runner_one(&scene, &mut sse).await;

    // 2. Seed a durable-task lane on the same fleet and connect durable-task-capable Runner 2.
    let (durable_task_id, task_turn_id) = seed::seed_durable_task_lane(&scene).await;
    let mut runner2 = connect_runner_two(&scene, &runner2_token).await;

    // 3. Expire Runner 1's dead connection lease and let TimerDispatcher bulk-reap Attempt 1.
    seed::expire_and_wait_for_reap(&scene, &killed).await;

    // 4. Runner 2 claims BOTH the reassigned chat lane (fence > killed.fence) and the task lane.
    let pair = receive_both_lanes(&mut runner2, &scene, &killed, &durable_task_id).await;

    // 5. Inject a stale late report from Runner 1 -> rejected 409 RUN_STALE_FENCING_TOKEN.
    assert_stale_late_report_rejected_409(&scene, &killed).await;

    // 6. Runner 2 streams incremental SSE activity, reports usage, and settles both lanes.
    finish_both_lanes(&mut runner2, &scene, &pair, &task_turn_id).await;
    runner2.close().await;

    // 7. Verify incremental SSE frames + terminal event, async settler drain, and HTTP parity.
    sse.wait_for_text(RUNNER2_CHUNK).await;
    sse.wait_for_text(CHAT_ANSWER).await;
    verify::wait_for_billing_settlement(&scene).await;
    verify::assert_turns_and_charges_http_parity(
        &client,
        &scene,
        &tenant_token,
        &task_turn_id,
        initial_balance,
    )
    .await;

    supervisor.shutdown().await;
    scene.cleanup().await;
}

async fn wallet_balance(scene: &Scenario) -> i64 {
    sqlx::query_scalar("SELECT balance_nanos FROM billing.wallets WHERE tenant_id = $1")
        .bind(&scene.tenant)
        .fetch_one(&mut *scene.booted.database.acquire().await.expect("db"))
        .await
        .expect("read initial wallet balance")
}

async fn enroll_runner_two(scene: &Scenario) -> String {
    let mut req = scenario_enrolment(&scene.fleet);
    req.assigned_policy.worker_count = 2;
    req.assigned_policy.durable_tasks_enabled = true;
    let enrolled = Runners::new(scene.booted.database.clone(), Entropy::new())
        .register(&req, "fixture:operator", scene.seeded_at)
        .await
        .expect("enroll runner 2");
    enrolled.token.expose().to_owned()
}

async fn connect_runner_two(scene: &Scenario, token: &str) -> Native {
    let mut native =
        Native::connect_at(scene.booted.runner_stream_address, token, Transport::H2).await;
    let mut facts = wire::capable_beat();
    if let Some(report) = facts
        .get_mut("capability_report")
        .and_then(Value::as_object_mut)
    {
        report.insert(af_wire::durable_task::CAPABILITY.to_owned(), json!(true));
    }
    native
        .send(
            StreamKind::Control,
            &json!({
                "type": "lease_heartbeat",
                "request_id": 3,
                "connection_id": native.owner,
                "host_facts": facts,
                "active_attempts": [],
                "parked": [],
                "closing": false
            }),
        )
        .await;
    let ack = native.expect(StreamKind::Control, "lease_ack").await;
    assert_eq!(*wire::pointer(&ack, "/answer/status"), "ok");
    native
        .send(
            StreamKind::Control,
            &json!({"type": "ready", "credits": 2, "revision": 1, "observed_assignments": 0}),
        )
        .await;
    native
}

async fn receive_both_lanes(
    runner2: &mut Native,
    scene: &Scenario,
    killed: &child::KilledRun,
    durable_task_id: &Uuid7,
) -> AssignedPair {
    let first = runner2.expect(StreamKind::Work, "run").await;
    let second = runner2.expect(StreamKind::Work, "run").await;
    let mut chat = None;
    let mut task = None;
    for msg in [first, second] {
        let payload = msg.pointer("/run").expect("run payload");
        let (run_id, fence) = wire::run_and_fence(payload);
        let turn = wire::pointer(payload, "/event/turn_id")
            .as_str()
            .expect("turn_id");
        if turn == scene.turn_id.as_str() {
            assert!(
                fence > killed.fence,
                "reassigned chat attempt must advance fencing_token"
            );
            chat = Some((run_id, fence));
        } else {
            let assigned_task = payload
                .pointer("/durable_task/durable_task_id")
                .and_then(Value::as_str);
            assert_eq!(assigned_task, Some(durable_task_id.as_str()));
            task = Some((run_id, fence));
        }
    }
    let (chat_run, chat_fence) = chat.expect("runner 2 receives reassigned chat lane");
    let (task_run, task_fence) = task.expect("runner 2 receives durable-task lane");
    AssignedPair {
        chat_run,
        chat_fence,
        task_run,
        task_fence,
    }
}

async fn assert_stale_late_report_rejected_409(scene: &Scenario, killed: &child::KilledRun) {
    let mut late_runner1 = Native::connect(scene, Transport::H2).await;
    let mut stale_report = wire::report_body(&killed.run_id, &scene.turn_id, killed.fence);
    if let Some(obj) = stale_report.as_object_mut() {
        obj.insert("requests".to_owned(), json!([]));
    }
    late_runner1
        .send(
            StreamKind::Reports,
            &json!({"type": "report", "request_id": 77, "request": stale_report}),
        )
        .await;
    let ack = late_runner1.expect(StreamKind::Reports, "report_ack").await;
    assert_eq!(*wire::pointer(&ack, "/answer/status"), "refused");
    assert_eq!(
        *wire::pointer(&ack, "/answer/error_code"),
        error_code::RUN_STALE_FENCING_TOKEN.as_str()
    );
    assert_eq!(*wire::pointer(&ack, "/answer/retryable"), false);
    late_runner1.close().await;
}

async fn finish_both_lanes(
    runner2: &mut Native,
    scene: &Scenario,
    pair: &AssignedPair,
    task_turn_id: &Uuid7,
) {
    runner2
        .send(
            StreamKind::Progress,
            &json!({
                "type": "progress",
                "run_id": pair.chat_run,
                "request": {
                    "frames": [{
                        "fleet_response_chunk": {
                            "text": RUNNER2_CHUNK,
                            "text_kind": "answer",
                            "stream_start": true,
                            "stream_contiguous": true,
                            "stream_seq": 0
                        }
                    }]
                }
            }),
        )
        .await;
    let mut chat_report = wire::report_body(&pair.chat_run, &scene.turn_id, pair.chat_fence);
    if let Some(obj) = chat_report.as_object_mut() {
        obj.insert("response_text".to_owned(), json!(CHAT_ANSWER));
    }
    submit_usage_and_report(runner2, &pair.chat_run, pair.chat_fence, &chat_report, 81).await;

    let mut task_report = wire::report_body(&pair.task_run, task_turn_id, pair.task_fence);
    if let Some(obj) = task_report.as_object_mut() {
        obj.insert("response_text".to_owned(), json!(TASK_ANSWER));
    }
    submit_usage_and_report(runner2, &pair.task_run, pair.task_fence, &task_report, 83).await;
}

async fn submit_usage_and_report(
    native: &mut Native,
    run_id: &str,
    fence: u64,
    report: &Value,
    req_id: u64,
) {
    native
        .send(
            StreamKind::Control,
            &json!({
                "type": "usage_report",
                "request_id": req_id,
                "attempt_id": run_id,
                "fencing_token": fence,
                "seq": 1,
                "lines": *wire::pointer(report, "/requests")
            }),
        )
        .await;
    let usage_ack = native.expect(StreamKind::Control, "usage_ack").await;
    assert_eq!(*wire::pointer(&usage_ack, "/answer/status"), "ok");

    native
        .send(
            StreamKind::Reports,
            &json!({"type": "report", "request_id": req_id + 1, "request": report}),
        )
        .await;
    let report_ack = native.expect(StreamKind::Reports, "report_ack").await;
    assert_eq!(*wire::pointer(&report_ack, "/answer/status"), "ok");
}
