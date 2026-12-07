//! Fixture helpers and scripted GitHub exchanges for shared-PR tests.

use std::borrow::Cow;

use af_core::{etag::sha256_hex, id::Uuid7};
use af_observability::verb_span::{AssignStage, ReportStage, VerbClock};
use af_wire::{
    decision::NamedQuestion,
    durable_task::{
        DecisionDurableTaskVersion, DurableTaskContext, DurableTaskEffectInput,
        DurableTaskFileChange, DurableTaskLimits, DurableTaskTarget,
    },
    report::{FailureClass, Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry},
};
use afd_db::test_util::mint_id;
use afd_fleet::{
    durable_task::{DurableTaskLifecycle as _, DurableTaskRun, PreparedDurableTask, PreparedPlan},
    run::{AssignRequest, AssignedRun, RunService},
};
use serde_json::{Value, json};

use super::super::{
    super::fixture::Case, fixture::Decisions, github_server::Server, publication_refusal::prepared,
};

pub(super) const H0: &str = "0000000000000000000000000000000000000000";
pub(super) const T0: &str = "1111111111111111111111111111111111111111";
pub(super) const H1: &str = "3333333333333333333333333333333333333333";
pub(super) const T1: &str = "2222222222222222222222222222222222222222";
pub(super) const H2: &str = "6666666666666666666666666666666666666666";
pub(super) const T2: &str = "7777777777777777777777777777777777777777";
pub(super) const BLOB1: &str = "5555555555555555555555555555555555555555";
pub(super) const BLOB2: &str = "8888888888888888888888888888888888888888";

pub(super) struct IssuedTaskRun {
    pub run_id: Uuid7,
    pub turn_id: String,
    pub fence: u64,
    pub task: DurableTaskContext<'static>,
}

impl IssuedTaskRun {
    pub(super) fn durable_run<'a>(&'a self, runner_id: &'a Uuid7) -> DurableTaskRun<'a> {
        DurableTaskRun {
            runner_id,
            run_id: &self.run_id,
            fencing_token: self.fence,
        }
    }
}

pub(super) async fn enable_task_runner(case: &Case, workers: i32) {
    let mut conn = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("runner connection");
    sqlx::query(
        "UPDATE runner.runners SET worker_count = $2, capability_report = jsonb_build_object($3, true) WHERE id = $1",
    )
    .bind(&case.held.runner)
    .bind(workers)
    .bind(af_wire::durable_task::CAPABILITY)
    .execute(&mut *conn)
    .await
    .expect("enable durable_tasks_v1 runner");
}

pub(super) async fn bind_shared_pr_tasks(fixture: &Decisions<'_>, titles: &[&str]) -> Vec<Uuid7> {
    let target = json!({
        "repository": "example/linkwarden", "repository_id": 101, "installation_id": 77,
        "number": 101, "branch": "repair", "base": "main",
        "head": H0, "tree": T0, "url": "https://github.com/example/linkwarden/pull/101"
    })
    .to_string();
    let questions: Vec<NamedQuestion> = serde_json::from_value(json!([{
        "name": "goal.fixed", "question": {"type": "noul",
            "instructions": "Is the shared PR fix complete?",
            "criteria": {"true": "Fixed.", "false": "Not fixed."}}
    }]))
    .expect("questions");
    let items: Vec<_> = titles
        .iter()
        .map(|title| {
            let objective = format!("Complete {title} on PR 101");
            let digest = sha256_hex(objective.as_bytes());
            PreparedDurableTask::from_parts(
                (*title).to_owned(),
                objective,
                questions.clone(),
                digest,
                target.clone(),
                DurableTaskLimits::default(),
            )
        })
        .collect();
    let plan = PreparedPlan::from_parts(
        fixture.case.held.turn_id.clone(),
        "shared-pr-plan".to_owned(),
        items,
    );
    fixture
        .tasks
        .bind(fixture.case.run(), &plan)
        .await
        .expect("bind shared PR tasks")
        .items
        .into_iter()
        .map(|item| item.durable_task_id.expect("bound task id"))
        .collect()
}

pub(super) async fn seed_checkpoint(case: &Case, task_id: &Uuid7, commit_oid: &str) -> Uuid7 {
    let (checkpoint_id, page_id) = (mint_id(), mint_id());
    let mut conn = case.held.fixtures.database.acquire().await.expect("conn");
    sqlx::query(
        "WITH ins AS ( \
            INSERT INTO runner.checkpoints ( \
                id, durable_task_id, fleet_id, workspace_id, generation, owner_run_id, owner_fence, \
                format_version, cipher, toolbox_digest, page_ids, upload_budget_bytes, uploaded_bytes, \
                logical_bytes, entry_count, manifest_root, history_digest, durable_task_generation, \
                stop_generation, mode, repository, commit_oid, covered_input_sequence, effect_watermark, \
                expires_at, ready_at, created_at, updated_at \
            ) VALUES ( \
                $1, $2, $3, $4, 1, $5, 1, 1, 'xchacha20poly1305', repeat('a', 64), ARRAY[$6::uuid], 0, 0, 0, 0, \
                repeat('b', 64), repeat('c', 64), 1, 0, 'incremental', 'github:101', $7, 1, 0, \
                now() + interval '1 hour', now(), now(), now() \
            ) RETURNING id \
         ) UPDATE fleet.durable_tasks SET checkpoint_id = (SELECT id FROM ins), checkpoint_sequence = 1 WHERE id = $2",
    )
    .bind(&checkpoint_id)
    .bind(task_id)
    .bind(&case.scope.fleet_id)
    .bind(&case.scope.workspace_id)
    .bind(&case.held.run_key)
    .bind(&page_id)
    .bind(commit_oid)
    .execute(&mut *conn)
    .await
    .expect("seed committed checkpoint");
    checkpoint_id
}

async fn send_report(
    plane: &RunService,
    case: &Case,
    target: (&str, &str, u64),
    outcome: Outcome,
    failure: Option<(FailureClass, &str)>,
    response_text: &str,
) {
    let (run_id, turn_id, fence) = target;
    let req = ReportRequest {
        run_id: Cow::Borrowed(run_id),
        turn_id: Cow::Borrowed(turn_id),
        fencing_token: fence,
        outcome,
        failure_reason: failure.map(|(class, _)| class),
        failure_detail: Cow::Borrowed(failure.map_or("", |(_, detail)| detail)),
        response_text: Cow::Borrowed(response_text),
        tokens: 1,
        requests: af_wire::usage::RequestLines::default(),
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(turn_id),
        },
        memory: Vec::new(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 1000,
            segments: None,
        },
        tool_calls: None,
        parked_until: None,
        durable_task: None,
        folded_through_sequence: None,
    };
    plane
        .report_with(
            &case.held.runner,
            &req,
            af_core::clock::now(),
            None,
            &mut VerbClock::<ReportStage>::untimed(),
        )
        .await
        .expect("settle report");
}

pub(super) async fn settle_chat_run(plane: &RunService, case: &Case) {
    let target = (
        case.held.run_key.as_str(),
        case.held.turn_id.as_str(),
        case.held.fence.as_u64(),
    );
    send_report(plane, case, target, Outcome::Processed, None, "started").await;
}

pub(super) async fn report_stopped(plane: &RunService, case: &Case, run: &IssuedTaskRun) {
    let target = (run.run_id.as_str(), run.turn_id.as_str(), run.fence);
    let failure = Some((FailureClass::RunnerCrash, "head moved"));
    send_report(plane, case, target, Outcome::FleetError, failure, "").await;
}

pub(super) async fn assign_task(plane: &RunService, case: &Case) -> Option<IssuedTaskRun> {
    let mut request = AssignRequest {
        runner: &case.held.runner,
        now: af_core::clock::now(),
        credits: 4,
        degraded: false,
        parked: &[],
        recovery: None,
    };
    plane
        .assign_fleet_with(
            &mut request,
            None,
            &mut VerbClock::<AssignStage>::untimed(),
            |payload, assigned: AssignedRun| IssuedTaskRun {
                run_id: assigned.run_id,
                turn_id: payload.event.turn_id.into_owned(),
                fence: payload.fencing_token,
                task: payload
                    .durable_task
                    .expect("assigned task payload")
                    .into_owned(),
            },
        )
        .await
        .expect("assign task run")
}

pub(super) async fn effect_input(
    case: &Case,
    run: &IssuedTaskRun,
    expected_head: &str,
    tested_tree: &str,
    path: &str,
    contents: &str,
) -> garde::Valid<DurableTaskEffectInput> {
    let mut input = prepared(
        case,
        DecisionDurableTaskVersion {
            durable_task_id: run.task.durable_task_id.to_string(),
            generation: run.task.generation,
        },
    )
    .await;
    input.fencing_token = run.fence;
    expected_head.clone_into(&mut input.expected_head);
    tested_tree.clone_into(&mut input.tested_tree);
    input.changes = vec![DurableTaskFileChange {
        path: path.to_owned(),
        contents: Some(contents.to_owned()),
    }];
    garde::Unvalidated::new(input)
        .validate()
        .expect("valid effect input")
}

pub(super) fn target_head_tree(target: &DurableTaskTarget) -> Option<(&str, &str)> {
    match target {
        DurableTaskTarget::ExistingPr { head, tree, .. } => Some((head.as_str(), tree.as_str())),
        DurableTaskTarget::ApiOnly => None,
    }
}

fn endpoint_at(branch: &str, sha: &str) -> Value {
    json!({"ref": branch, "sha": sha, "repo": {"id": 101, "full_name": "example/linkwarden", "default_branch": "main"}})
}

fn push_gh(server: &Server, method: &str, path: &str, response: &Value) {
    server.push(json!({
        "fixture_request": {"method": method, "path": format!("/repos/example/linkwarden/{path}")},
        "response": response
    }));
}

pub(super) fn script_head_check(server: &Server, head: &str) {
    push_gh(
        server,
        "GET",
        "pulls/101",
        &json!({
            "number": 101, "state": "open", "merged": false,
            "head": endpoint_at("repair", head), "base": endpoint_at("main", H0)
        }),
    );
    push_gh(
        server,
        "GET",
        "branches/repair",
        &json!({"protected": false, "commit": {"sha": head}}),
    );
}

pub(super) fn script_head_moved(server: &Server, head: &str, tree: &str) {
    script_head_check(server, head);
    push_gh(
        server,
        "GET",
        &format!("git/commits/{head}"),
        &json!({"sha": head, "tree": {"sha": tree}}),
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "scripted GitHub publication fixture"
)]
pub(super) fn script_publish(
    server: &Server,
    parent_head: &str,
    parent_tree: &str,
    blob_b64: &str,
    blob_sha: &str,
    file_path: &str,
    new_tree: &str,
    new_commit: &str,
) {
    script_head_moved(server, parent_head, parent_tree);
    push_gh(
        server,
        "GET",
        &format!("git/trees/{parent_tree}"),
        &json!({"tree": [], "truncated": false}),
    );
    server.push(json!({
        "fixture_request": {"method": "POST", "path": "/repos/example/linkwarden/git/blobs",
            "body": {"encoding": "base64", "content": blob_b64}},
        "response": {"sha": blob_sha}
    }));
    server.push(json!({
        "fixture_request": {"method": "POST", "path": "/repos/example/linkwarden/git/trees",
            "body": {"base_tree": parent_tree, "tree": [{"path": file_path, "mode": "100644", "type": "blob", "sha": blob_sha}]}},
        "response": {"sha": new_tree}
    }));
    server.push(json!({
        "fixture_request": {
            "method": "POST", "path": "/graphql", "publication": true,
            "expected_head": parent_head,
            "file_changes": {"additions": [{"path": file_path, "contents": blob_b64}], "deletions": []}
        },
        "response": {"data": {"createCommitOnBranch": {"commit": {
            "oid": new_commit, "tree": {"oid": new_tree},
            "parents": {"nodes": [{"oid": parent_head}]}
        }}}}
    }));
}
