//! The pull request a durable task fixes across two hosts (`M265_001` §8
//! Dimension 8.4): its repository, served over `file://`; the GitHub its
//! daemon publishes to, scripted; the failing check that wakes it; and the
//! loop each host runs it with.
#![cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "KVM entry points run on Linux; helpers stay typechecked on every host"
    )
)]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_webhook::Scheme;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskContext, DurableTaskDisposition, DurableTaskEffectState,
    DurableTaskReport, DurableTaskState,
};
use af_wire::policy::ExecutionPolicy;
use afd_fleet::test_util::github::{Server, script_head_check, script_publish};
use afr_agent::{AgentEngine, AgentRun, Completed, Failure, Needs, ResultOutcome, RunOutput};
use afr_tools::catalog::FILE_WRITE;
use serde_json::json;

use super::wait::{DEADLINE, POLL};
use crate::definition_code::{git, git_output};
use crate::e2e::Scenario;
use crate::fake_model::{FakeModel, Transcript, call, say};

/// The fleet that runs the task, and the task's title.
pub(super) const FLEET: &str = "pr-fixer";
/// The pull request [`Server`] scripts: `example/linkwarden` number 101, from
/// `repair` into `main`.
const REPOSITORY: &str = "example/linkwarden";
const REPOSITORY_ID: u64 = 101;
const NUMBER: u64 = 101;
const BRANCH: &str = "repair";
const BASE_BRANCH: &str = "main";
/// The directory the repository is checked out into, in the sandbox's workspace.
const CHECKOUT: &str = "linkwarden";
/// What the base commit holds.
const README: &str = "linkwarden\n";
/// The loop's publication tool (`afr_agent` `loop/publication`).
const PROPOSE_CHANGE: &str = "propose_change";
/// The validation `propose_change` runs between its two snapshots.
const VALIDATION: [&str; 1] = ["true"];
/// The validation's time limit: the most `propose_change` admits.
const VALIDATION_SECONDS: u32 = 600;
/// What a chat run answers the task's stop report with.
const NOTED: &str = "noted";
/// What a run the goal check judged blocked answers (`afr_agent`
/// `loop/durable_task.rs`, `GOAL_BLOCKED`).
const JUDGED_BLOCKED: &str = "The goal check judged this task blocked, or done while a statement is unmet. Tell the fleet what the task needs with `agentsfleet fleet steer`, or change what counts as done in the browser.";
/// What the platform App's vault bag verifies a delivery with.
const WEBHOOK_SECRET: &str = "pr-fixer-webhook-secret";
/// The bound on the daemon's GitHub and storage client: `afd_identity::direct`
/// builds none without one, and this is the daemon's own storage client's
/// (`agentsfleetd` `serve/guarded.rs`).
pub(super) const GITHUB_TIMEOUT: Duration = Duration::from_secs(300);

/// One file a run adds, and what the daemon publishes it as.
pub(super) struct Change {
    path: &'static str,
    content: &'static str,
    /// `content`, standard base64, as the publication carries it.
    base64: &'static str,
}

/// The first host's change.
pub(super) const FIX_ONE: Change = Change {
    path: "fix-one.md",
    content: "fix one\n",
    base64: "Zml4IG9uZQo=",
};
/// The second host's fix, on top of the first.
pub(super) const FIX_TWO: Change = Change {
    path: "fix-two.md",
    content: "fix two\n",
    base64: "Zml4IHR3bwo=",
};

/// A commit and its tree.
struct Commit {
    head: String,
    tree: String,
}

/// A commit a run publishes, and the blob of the file it adds.
struct Published {
    commit: Commit,
    blob: String,
}

/// The pull request's repository: the base the bare origin serves, and the
/// two commits the runs publish on top of it, made with `git` so every object
/// name is the one the sandbox computes.
pub(super) struct PullRequest {
    _origins: tempfile::TempDir,
    /// What a runner fetches the repository from.
    pub(super) origin: String,
    base: Commit,
    one: Published,
    two: Published,
}

impl PullRequest {
    pub(super) fn new() -> Self {
        let origins = tempfile::tempdir().expect("an origins directory");
        let work = origins.path().join("work");
        fs::create_dir_all(&work).expect("a working directory");
        fs::write(work.join("README.md"), README).expect("the README writes");
        git(&work, &["init", "--quiet", "--initial-branch", BRANCH]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "--message", "base"]);
        let base = commit(&work);
        // The grant's base: a chat run checks the repository out at `main`,
        // a task run at the pull request's branch.
        git(&work, &["branch", BASE_BRANCH]);
        let served = origins.path().join(format!("{REPOSITORY}.git"));
        git(
            origins.path(),
            &[
                "clone",
                "--quiet",
                "--bare",
                &work.to_string_lossy(),
                &served.to_string_lossy(),
            ],
        );
        // After the clone: the origin holds only the base, as the branch did
        // before either run published.
        let one = publish(&work, &FIX_ONE);
        let two = publish(&work, &FIX_TWO);
        let origin = format!("file://{}/", origins.path().display());
        Self {
            _origins: origins,
            origin,
            base,
            one,
            two,
        }
    }

    /// The stored target of a task bound to this pull request.
    pub(super) fn target(&self, installation: u64) -> String {
        json!({
            "repository": REPOSITORY, "repository_id": REPOSITORY_ID,
            "installation_id": installation, "number": NUMBER,
            "branch": BRANCH, "base": BASE_BRANCH,
            "head": self.base.head, "tree": self.base.tree,
            "url": format!("https://github.com/{REPOSITORY}/pull/{NUMBER}"),
        })
        .to_string()
    }

    /// The commit the first run publishes.
    pub(super) fn first(&self) -> &str {
        &self.one.commit.head
    }

    /// The commit the second run publishes.
    pub(super) fn second(&self) -> &str {
        &self.two.commit.head
    }

    /// The first commit's tree, and the second's.
    pub(super) fn trees(&self) -> (&str, &str) {
        (&self.one.commit.tree, &self.two.commit.tree)
    }

    /// The base commit.
    pub(super) fn base(&self) -> &str {
        &self.base.head
    }

    /// Every GitHub request the scenario's daemon makes, in order. Each run:
    /// the head check before it is issued, its publication, then its blocked
    /// report's read of the pull request and its checks, and the same read
    /// again in the recheck after the report commits.
    pub(super) fn script(&self, server: &Server) {
        script_run(server, &self.base, &self.one, &FIX_ONE);
        script_run(server, &self.one.commit, &self.two, &FIX_TWO);
    }
}

fn script_run(server: &Server, parent: &Commit, published: &Published, change: &Change) {
    script_head_check(server, &parent.head);
    script_publish(
        server,
        &parent.head,
        &parent.tree,
        change.base64,
        &published.blob,
        change.path,
        &published.commit.tree,
        &published.commit.head,
    );
    for _read in ["report", "recheck"] {
        script_pending_check(server, &published.commit.head);
    }
}

/// The pull request open at `head`, whose one check is still running.
fn script_pending_check(server: &Server, head: &str) {
    let repository = json!({"id": REPOSITORY_ID, "full_name": REPOSITORY});
    server.push(json!({
        "fixture_request": {"method": "GET", "path": format!("/repos/{REPOSITORY}/pulls/{NUMBER}")},
        "response": {"number": NUMBER, "state": "open", "merged": false,
            "head": {"sha": head, "ref": BRANCH, "repo": repository},
            "base": {"sha": "0".repeat(40), "ref": BASE_BRANCH, "repo": repository}}
    }));
    server.push(json!({
        "fixture_request": {"method": "GET",
            "path": format!("/repos/{REPOSITORY}/commits/{head}/check-runs?filter=latest&per_page=100")},
        "response": {"total_count": 1, "check_runs": [{"id": 100, "name": "test",
            "app": {"slug": "github-actions"}, "head_sha": head,
            "status": "in_progress", "conclusion": null}]}
    }));
}

/// The commit `work` is at.
fn commit(work: &Path) -> Commit {
    Commit {
        head: git_output(work, &["rev-parse", "HEAD"]),
        tree: git_output(work, &["show", "--no-patch", "--format=%T", "HEAD"]),
    }
}

/// Commits `change` in `work`.
fn publish(work: &Path, change: &Change) -> Published {
    fs::write(work.join(change.path), change.content).expect("the change writes");
    let blob = git_output(work, &["hash-object", change.path]);
    git(work, &["add", change.path]);
    git(work, &["commit", "--quiet", "--message", change.path]);
    Published {
        commit: commit(work),
        blob,
    }
}

/// A host's model: a task run writes `change` and proposes it in one action
/// group; a chat run notes the task's stop report.
pub(super) fn fixer(change: &'static Change) -> (FakeModel, Transcript) {
    FakeModel::deciding(move |asked| {
        if !asked.tools.iter().any(|tool| tool == PROPOSE_CHANGE) {
            return vec![say(NOTED)];
        }
        let path = format!("{CHECKOUT}/{}", change.path);
        vec![
            call(
                &format!("write-{}", change.path),
                FILE_WRITE.name(),
                json!({"path": path, "content": change.content}),
            ),
            call(
                &format!("propose-{}", change.path),
                PROPOSE_CHANGE,
                json!({"validation": VALIDATION, "timeout_seconds": VALIDATION_SECONDS}),
            ),
        ]
    })
}

/// The real loop for a task run, standing in for the goal check after its
/// action group.
///
/// A booted lane cannot answer a goal check: the supervisor's decision client
/// dials the decision profile's public endpoint through the runner's guarded
/// egress (`af_providers::decision::client`). With no decision model the loop
/// stops the run after its first action group (`afr_agent` `loop/durable_task.rs`,
/// `assess_durable_task`) and files no task report. This ends that stopped run
/// as a check that judged the task blocked ends it: answered, carrying a
/// `blocked` report with no decision call. The supervisor sends a task report
/// only with a processed run (`afr_supervisor` `report/mod.rs`, `report`), so a
/// report on the stopped run would never reach the daemon. Its publication,
/// checkpoint and restore stay the loop's and the supervisor's own.
#[derive(Debug)]
pub(super) struct Unjudged(afr_agent::Loop);

impl Unjudged {
    /// The hosted catalog's loop over `model`.
    pub(super) fn over(model: FakeModel) -> Self {
        let network = af_egress::Network::new().expect("the runner's egress client builds");
        Self(afr_agent::Loop::new(
            afr_tools::Catalog::hosted(Arc::new(network)),
            model,
        ))
    }
}

#[async_trait::async_trait]
impl AgentEngine for Unjudged {
    async fn prepare_durable_task(
        &self,
        run: &af_wire::run::RunPayload<'_>,
        verbs: &dyn afr_tools::RunVerbs,
    ) -> afr_agent::Result<Option<afr_agent::PreparedDurableTask>> {
        self.0.prepare_durable_task(run, verbs).await
    }

    fn admit(&self, policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        self.0.admit(policy)
    }

    async fn run(&self, run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        let mut output = self.0.run(run).await?;
        let stopped = matches!(
            &output.result.outcome,
            ResultOutcome::Failed(Failure { class: None, .. })
        );
        let report = output
            .recovery
            .as_ref()
            .filter(|_| stopped && output.task.is_none())
            .map(|recovery| blocked(&recovery.task));
        if report.is_some() {
            output.task = report;
            output.result.outcome = ResultOutcome::Completed(Completed);
            output.result.content = JUDGED_BLOCKED.into();
        }
        Ok(output)
    }
}

/// A blocked report on `task` as its run last read it.
fn blocked(task: &DurableTaskContext<'_>) -> DurableTaskReport {
    DurableTaskReport {
        durable_task: DecisionDurableTaskVersion {
            durable_task_id: task.durable_task_id.clone().into_owned(),
            generation: task.generation,
        },
        disposition: DurableTaskDisposition::Blocked,
        decision_call_id: None,
        checkpoint_id: None,
        covered_input_sequence: task.covered_input_sequence,
        effect_watermark: task.confirmed_effect_watermark,
    }
}

/// The installation the scenario's workspace connected.
pub(super) async fn installation(scene: &Scenario) -> u64 {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let installation: String = sqlx::query_scalar(
        "SELECT external_account_id FROM connector.installs \
          WHERE workspace_id = $1 AND provider = $2",
    )
    .bind(&scene.workspace)
    .bind(afd_connector::Provider::GitHub.id())
    .fetch_one(&mut *conn)
    .await
    .expect("the workspace's GitHub installation");
    installation.parse().expect("a numeric installation id")
}

/// Seals the platform App's webhook secret into the platform workspace
/// `admin`, where a GitHub delivery is verified.
pub(super) async fn seal_webhook_secret(scene: &Scenario, admin: &Uuid7) {
    crate::definition_install::seal(
        &scene.booted,
        admin,
        "github-app",
        &json!({"webhook_secret": WEBHOOK_SECRET}).to_string(),
        scene.seeded_at,
    )
    .await;
}

/// Delivers GitHub's signed `check_run` for a check on `head` that finished
/// failing.
pub(super) async fn fail_check(scene: &Scenario, installation: u64, head: &str) {
    let body = json!({
        "action": "completed",
        "check_run": {"head_sha": head, "status": "completed", "conclusion": "failure"},
        "repository": {"id": REPOSITORY_ID, "full_name": REPOSITORY},
        "installation": {"id": installation},
    })
    .to_string();
    let signature = af_webhook::test_util::signature(
        Scheme::BodyHex,
        WEBHOOK_SECRET.as_bytes(),
        None,
        body.as_bytes(),
    )
    .expect("the delivery signs");
    let response = afd_identity::direct(DEADLINE)
        .build()
        .expect("a bounded delivery client")
        .post(format!("{}/v1/ingress/github", scene.base))
        .header(Scheme::BodyHex.signature_header(), signature)
        .header("x-github-event", "check_run")
        .header("x-github-delivery", head)
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .expect("the delivery answers");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
}

/// What the scenario holds about `task` when a wait on it runs out, so the
/// failure names its cause: the task row, its runs, its turns and the stop
/// reports the chat was handed (each with its status and failure), its
/// publications, and every request the GitHub stand-in saw.
pub(super) async fn evidence(scene: &Scenario, task: &Uuid7, github: &Server) -> String {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let rows: String = sqlx::query_scalar(
        "SELECT jsonb_pretty(jsonb_build_object(            'task', (SELECT jsonb_build_object('status', status, 'generation', generation,                      'stop_generation', stop_generation, 'head', target->>'head',                      'input_sequence', input_sequence,                      'covered_input_sequence', covered_input_sequence,                      'effect_cursor', effect_cursor,                      'confirmed_effect_watermark', confirmed_effect_watermark,                      'checkpoint_id', checkpoint_id, 'wait_sequence', wait_sequence,                      'wait_expected_head', wait_expected_head,                      'wait_cancelled_at', wait_cancelled_at, 'used_runs', used_runs)                     FROM fleet.durable_tasks WHERE id = $1),            'runs', (SELECT jsonb_agg(jsonb_build_object('id', id, 'runner_id', runner_id,                      'status', status, 'generation', durable_task_generation,                      'settled_at', settled_at) ORDER BY created_at)                     FROM thread.runs WHERE durable_task_id = $1),            'turns', (SELECT jsonb_agg(jsonb_build_object('id', id, 'actor', actor,                       'status', status, 'failure_reason', failure_reason,                       'failure_detail', failure_detail, 'answer_text', answer_text,                       'request', request_json) ORDER BY sequence)                      FROM thread.turns WHERE durable_task_id = $1 OR actor = $2),            'effects', (SELECT jsonb_agg(jsonb_build_object('ordinal', ordinal,                         'status', status, 'expected_head', expected_head,                         'tested_tree', tested_tree, 'commit_oid', commit_oid,                         'runner_id', original_runner_id) ORDER BY ordinal)                        FROM fleet.durable_task_effects WHERE durable_task_id = $1)))",
    )
    .bind(task)
    .bind(format!("durable_task_report:{task}"))
    .fetch_one(&mut *conn)
    .await
    .expect("read the task's evidence");
    format!("{rows}\n{}", github.evidence())
}

/// Waits until `task` is blocked with its wait armed on `head`.
pub(super) async fn wait_for_blocked_on(
    scene: &Scenario,
    task: &Uuid7,
    head: &str,
    github: &Server,
) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut armed = false;
    while !armed && tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        armed = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM fleet.durable_tasks \
              WHERE id = $1 AND status = $2 AND wait_expected_head = $3 \
                AND wait_sequence IS NOT NULL AND wait_cancelled_at IS NULL)",
        )
        .bind(task)
        .bind(DurableTaskState::Blocked.as_str())
        .bind(head)
        .fetch_one(&mut *conn)
        .await
        .expect("read the task's wait");
        if !armed {
            tokio::time::sleep(POLL).await;
        }
    }
    let evidence = if armed {
        String::new()
    } else {
        evidence(scene, task, github).await
    };
    assert!(
        armed,
        "task {task} did not block waiting on {head}:\n{evidence}"
    );
}

/// Waits until the fleet's chat has settled every turn queued for it.
pub(super) async fn wait_for_chat_settled(scene: &Scenario, task: &Uuid7, github: &Server) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut settled = false;
    while !settled && tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        settled = sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM thread.turns \
              WHERE thread_id = $1 AND durable_task_id IS NULL AND settled_at IS NULL)",
        )
        .bind(&scene.fleet)
        .fetch_one(&mut *conn)
        .await
        .expect("read the chat's queue");
        if !settled {
            tokio::time::sleep(POLL).await;
        }
    }
    let evidence = if settled {
        String::new()
    } else {
        evidence(scene, task, github).await
    };
    assert!(
        settled,
        "the chat did not settle the task's stop report:\n{evidence}"
    );
}

/// Waits until `server` has answered every request scripted for it.
pub(super) async fn wait_for_drained(scene: &Scenario, task: &Uuid7, server: &Server) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while server.pending() > 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(POLL).await;
    }
    let drained = server.pending() == 0;
    let evidence = if drained {
        String::new()
    } else {
        evidence(scene, task, server).await
    };
    assert!(
        drained,
        "a scripted GitHub request never arrived:\n{evidence}"
    );
}

/// Each confirmed publication of `task`, in order: the head it expected, the
/// tree it tested, the commit it made and the runner that made it.
pub(super) async fn confirmed(
    scene: &Scenario,
    task: &Uuid7,
) -> Vec<(String, String, String, Uuid7)> {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    sqlx::query_as(
        "SELECT expected_head, tested_tree, commit_oid, original_runner_id \
           FROM fleet.durable_task_effects \
          WHERE durable_task_id = $1 AND status = $2 ORDER BY ordinal",
    )
    .bind(task)
    .bind(DurableTaskEffectState::Confirmed.as_str())
    .fetch_all(&mut *conn)
    .await
    .expect("read the task's publications")
}
