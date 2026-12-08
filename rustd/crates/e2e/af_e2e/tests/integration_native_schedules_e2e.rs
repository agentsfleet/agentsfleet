//! Dimension 5.1: end-to-end schedule management, native jittered cron firing,
//! one-shot sleep, atomic early-cancel race, and retired-route refusal through
//! a live booted `agentsfleetd`, live PostgreSQL + NATS, real runner loop, and
//! the built `agentsfleet` CLI binary (`M266_001` §5).
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test target: unmet e2e preconditions and assertions fail loudly"
)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use af_core::clock;
use af_core::env::{EnvSource as _, ProcessEnv};
use af_core::id::Uuid7;
use afd_bus::Subject;
use agentsfleetd::supervisor::Supervisor;
use jiff_sqlx::ToSqlx as _;
use serde_json::{Value, json};
use sqlx::Row as _;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

use crate::e2e::{Scenario, scenario_with_provider};
use crate::e2e_seed_keys::seed_tenant_key;
use crate::fake_model::{FakeModel, call, say};
use crate::integration_tenant_registry::{mint_tenant_token, provider_granting};
use crate::integration_timer_sleep::{spawn_api_runner, wait_turn_status};

const DEADLINE: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(50);
const ONE_SHOT_PROMPT: &str = "Wake from native one-shot timer";
const CANCELLED_PROMPT: &str = "Timer cancelled by early user reply";
const CANCEL_ANSWER: &str = "Handled early user message.";
const CRON_MESSAGE: &str = "Run scheduled native check";
const CRON_ANSWER: &str = "Completed native scheduled run.";

static BUILT_CLI: OnceCell<PathBuf> = OnceCell::const_new();

fn repo_root() -> PathBuf {
    let manifest = ProcessEnv
        .get("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR set by cargo");
    Path::new(&manifest)
        .ancestors()
        .nth(4)
        .expect("workspace root is 4 ancestors above af_e2e")
        .to_path_buf()
}

async fn ensure_built_cli() -> &'static PathBuf {
    BUILT_CLI
        .get_or_init(async || {
            let cli_dir = repo_root().join("cli");
            let entry = cli_dir.join("dist/bin/agentsfleet.js");
            if !entry.exists() {
                for args in [&["install", "--frozen-lockfile"][..], &["run", "build"][..]] {
                    let out = tokio::process::Command::new("bun")
                        .args(args)
                        .current_dir(&cli_dir)
                        .output()
                        .await
                        .expect("bun command runs in cli/");
                    assert!(
                        out.status.success(),
                        "bun {:?} failed: {}",
                        args,
                        String::from_utf8_lossy(&out.stderr)
                    );
                }
            }
            assert!(
                entry.exists(),
                "built CLI entrypoint exists at {}",
                entry.display()
            );
            entry
        })
        .await
}

fn write_cli_state(state_dir: &Path, tenant: &Uuid7, workspace: &Uuid7) {
    let body = json!({
        "tenant_id": tenant.as_str(),
        "current_workspace_id": workspace.as_str(),
        "items": [{
            "workspace_id": workspace.as_str(),
            "name": "e2e-native-schedules",
            "created_at": "2026-12-08T00:00:00Z"
        }]
    });
    std::fs::write(state_dir.join("workspaces.json"), body.to_string())
        .expect("write CLI workspaces.json");
}

async fn run_cli_json(
    entry: &Path,
    state_dir: &Path,
    api_url: &str,
    api_key: &str,
    args: &[&str],
) -> Value {
    let output = tokio::process::Command::new("bun")
        .arg(entry)
        .args(args)
        .env("AGENTSFLEET_API_URL", api_url)
        .env("AGENTSFLEET_API_KEY", api_key)
        .env("AGENTSFLEET_STATE_DIR", state_dir)
        .env("AGENTSFLEET_TELEMETRY_DISABLED", "1")
        .env("NO_COLOR", "1")
        .output()
        .await
        .expect("spawn built agentsfleet CLI");
    assert!(
        output.status.success(),
        "CLI {:?} failed (status={}): stdout={} stderr={}",
        args,
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("CLI --json output parses as JSON")
}

async fn wait_turn_by_producer(
    scene: &Scenario,
    producer: &str,
    expected_status: &str,
) -> (Uuid7, String) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("db conn");
        let row = sqlx::query(
            "SELECT id, status, answer FROM ( \
               SELECT id, status, ''::text AS answer, created_at FROM exec.inbox \
                WHERE fleet_id = $1 AND producer = $2 \
               UNION ALL \
               SELECT id, status, COALESCE(answer_text, '') AS answer, created_at FROM exec.messages \
                WHERE fleet_id = $1 AND producer = $2 \
             ) t ORDER BY created_at DESC LIMIT 1",
        )
        .bind(&scene.fleet)
        .bind(producer)
        .fetch_optional(&mut *conn)
        .await
        .expect("turn by producer query");
        if let Some(row) = row {
            let status: String = row.try_get("status").expect("status");
            if status == expected_status {
                let id: Uuid7 = row.try_get("id").expect("id");
                let answer: String = row.try_get("answer").expect("answer");
                return (id, answer);
            }
        }
        tokio::time::sleep(POLL).await;
    }
    panic!("turn with producer={producer} did not reach status={expected_status}");
}

async fn wait_for_armed_timer(scene: &Scenario, prompt: &str) -> Uuid7 {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("db conn");
        let row: Option<Uuid7> = sqlx::query_scalar(
            "SELECT id FROM thread.timers \
              WHERE fleet_id = $1 AND prompt = $2 \
                AND cancelled_at IS NULL AND fired_at IS NULL \
              ORDER BY created_at DESC LIMIT 1",
        )
        .bind(&scene.fleet)
        .bind(prompt)
        .fetch_optional(&mut *conn)
        .await
        .expect("armed timer query");
        if let Some(id) = row {
            return id;
        }
        tokio::time::sleep(POLL).await;
    }
    panic!("armed timer with prompt {prompt:?} never appeared");
}

async fn nudge_schedule_timer_due(scene: &Scenario, schedule_id: &Uuid7) {
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    sqlx::query(
        "UPDATE thread.timers SET fire_at = $1 \
          WHERE schedule_id = $2 AND cancelled_at IS NULL AND fired_at IS NULL",
    )
    .bind(clock::before(clock::now(), Duration::from_secs(1)).to_sqlx())
    .bind(schedule_id)
    .execute(&mut *conn)
    .await
    .expect("age schedule timer fire_at past due");
    scene
        .booted
        .bus
        .publish(&Subject::TimersWake, "")
        .await
        .expect("publish timers wake");
}

async fn post_user_message(
    client: &reqwest::Client,
    scene: &Scenario,
    token: &str,
    message: &str,
) -> Uuid7 {
    let url = format!(
        "{}/v1/workspaces/{}/fleets/{}/messages",
        scene.base, scene.workspace, scene.fleet
    );
    let response = client
        .post(&url)
        .bearer_auth(token)
        .json(&json!({
            "message": message,
            "operation_id": afd_db::test_util::mint_id().as_str()
        }))
        .send()
        .await
        .expect("post user follow-up message");
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    let body: Value = response.json().await.expect("message response JSON");
    Uuid7::parse(
        body.get("turn_id")
            .and_then(Value::as_str)
            .expect("turn_id"),
    )
    .expect("turn UUIDv7")
}

async fn verify_retired_routes_return_404(
    client: &reqwest::Client,
    scene: &Scenario,
    token: &str,
    schedule_id: &str,
) {
    let retired_ingress = format!(
        "{}{}",
        scene.base,
        concat!("/v1/ingress/", "q", "stash", "/schedules")
    );
    let ingress_res = client.post(&retired_ingress).send().await.expect("ingress");
    assert_eq!(ingress_res.status(), reqwest::StatusCode::NOT_FOUND);

    let retired_sync = format!(
        "{}/v1/workspaces/{}/fleets/{}/schedules/{schedule_id}/sync",
        scene.base, scene.workspace, scene.fleet
    );
    let sync_res = client
        .post(&retired_sync)
        .bearer_auth(token)
        .send()
        .await
        .expect("sync");
    assert_eq!(sync_res.status(), reqwest::StatusCode::NOT_FOUND);
}

async fn assert_cancelled_timer_never_fires(scene: &Scenario, timer_id: &Uuid7) {
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    let (cancelled, fired, fired_count): (bool, bool, i32) = sqlx::query_as(
        "SELECT cancelled_at IS NOT NULL, fired_at IS NOT NULL, fired_count \
           FROM thread.timers WHERE id = $1",
    )
    .bind(timer_id)
    .fetch_one(&mut *conn)
    .await
    .expect("read cancelled timer row");
    assert!(cancelled, "matching message atomically cancels timer");
    assert!(!fired, "cancelled timer never stamps fired_at");
    assert_eq!(fired_count, 0, "cancelled timer never fires");
}

async fn exercise_cli_schedule_lifecycle(
    cli_entry: &Path,
    state_dir: &Path,
    client: &reqwest::Client,
    scene: &Scenario,
    token: &str,
) {
    let created = run_cli_json(
        cli_entry,
        state_dir,
        &scene.base,
        token,
        &[
            "fleet",
            "schedule",
            "create",
            scene.fleet.as_str(),
            "--cron",
            "*/5 * * * *",
            "--message",
            CRON_MESSAGE,
            "--timezone",
            "UTC",
            "--json",
        ],
    )
    .await;
    let schedule_id = created
        .get("schedule_id")
        .and_then(Value::as_str)
        .expect("schedule_id")
        .to_owned();
    let schedule_uuid = Uuid7::parse(&schedule_id).expect("schedule UUIDv7");
    assert_eq!(
        created.get("status").and_then(Value::as_str),
        Some("active")
    );
    assert!(created.get("next_run_at").and_then(Value::as_str).is_some());
    assert!(created.get("sync").is_none(), "retired sync field absent");

    let listed = run_cli_json(
        cli_entry,
        state_dir,
        &scene.base,
        token,
        &["fleet", "schedule", "list", scene.fleet.as_str(), "--json"],
    )
    .await;
    let schedules = listed
        .get("schedules")
        .and_then(Value::as_array)
        .expect("schedules array");
    assert!(
        schedules
            .iter()
            .any(|row| row.get("schedule_id").and_then(Value::as_str) == Some(schedule_id.as_str()))
    );

    nudge_schedule_timer_due(scene, &schedule_uuid).await;
    let (_, cron_answer) = wait_turn_by_producer(
        scene,
        afd_turns::Producer::ScheduleFire.as_str(),
        af_core::turn::status::PROCESSED,
    )
    .await;
    assert_eq!(cron_answer, CRON_ANSWER);
    verify_cron_rescheduled(scene, &schedule_uuid).await;
    verify_retired_routes_return_404(client, scene, token, &schedule_id).await;
    delete_schedule_and_assert_cascade(
        cli_entry,
        state_dir,
        scene,
        token,
        &schedule_id,
        &schedule_uuid,
    )
    .await;
}

async fn verify_cron_rescheduled(scene: &Scenario, schedule_uuid: &Uuid7) {
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    let (fired_count, still_recurring): (i32, bool) = sqlx::query_as(
        "SELECT fired_count, fired_at IS NULL AND cancelled_at IS NULL AND fire_at > now() \
           FROM thread.timers WHERE schedule_id = $1",
    )
    .bind(schedule_uuid)
    .fetch_one(&mut *conn)
    .await
    .expect("cron timer advanced");
    assert_eq!(fired_count, 1);
    assert!(
        still_recurring,
        "recurring cron rescheduled next future tick"
    );
}

async fn delete_schedule_and_assert_cascade(
    cli_entry: &Path,
    state_dir: &Path,
    scene: &Scenario,
    token: &str,
    schedule_id: &str,
    schedule_uuid: &Uuid7,
) {
    let deleted = run_cli_json(
        cli_entry,
        state_dir,
        &scene.base,
        token,
        &[
            "fleet",
            "schedule",
            "delete",
            scene.fleet.as_str(),
            schedule_id,
            "--json",
        ],
    )
    .await;
    assert_eq!(deleted.get("deleted").and_then(Value::as_bool), Some(true));
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    let remaining: i64 =
        sqlx::query_scalar("SELECT count(*) FROM thread.timers WHERE schedule_id = $1")
            .bind(schedule_uuid)
            .fetch_one(&mut *conn)
            .await
            .expect("count deleted schedule timers");
    assert_eq!(remaining, 0, "schedule delete cascades its timer row");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_e2e_native_schedules_and_early_cancel_timers() {
    let cli_entry = ensure_built_cli().await;
    let mut supervisor = Supervisor::new();
    let provider =
        provider_granting("fleet:read fleet:write schedule:read schedule:write secret:read").await;
    let scene = scenario_with_provider(&mut supervisor, Some(&provider)).await;
    let tenant_token = mint_tenant_token();
    seed_tenant_key(&scene.booted, &scene.tenant, &tenant_token, scene.seeded_at).await;

    let state_dir = tempfile::tempdir().expect("CLI state dir");
    write_cli_state(state_dir.path(), &scene.tenant, &scene.workspace);
    let home = tempfile::tempdir().expect("runner home");
    let shutdown = CancellationToken::new();
    let (model, _transcript) = FakeModel::new(vec![
        vec![call(
            "sleep-1",
            "schedule",
            json!({ "duration_seconds": 2, "prompt": ONE_SHOT_PROMPT }),
        )],
        vec![call(
            "sleep-2",
            "schedule",
            json!({ "duration_seconds": 60, "timer_condition": "any", "prompt": CANCELLED_PROMPT }),
        )],
        vec![say(CANCEL_ANSWER)],
        vec![say(CRON_ANSWER)],
    ]);
    let runner = spawn_api_runner(&scene, home.path(), model, shutdown.clone());
    let client = afd_identity::direct(DEADLINE)
        .build()
        .expect("e2e HTTP client builds");

    wait_turn_status(&scene, &scene.turn_id, af_core::turn::status::SLEEPING).await;
    let (timer_turn_id, _) = wait_turn_by_producer(
        &scene,
        afd_turns::Producer::TimerFire.as_str(),
        af_core::turn::status::SLEEPING,
    )
    .await;
    assert_ne!(timer_turn_id, scene.turn_id);
    let armed_cancel_timer = wait_for_armed_timer(&scene, CANCELLED_PROMPT).await;

    let reply_turn = post_user_message(&client, &scene, &tenant_token, "Cancel sleep now").await;
    assert_cancelled_timer_never_fires(&scene, &armed_cancel_timer).await;
    scene
        .booted
        .bus
        .publish(&Subject::TimersWake, "")
        .await
        .expect("publish timers wake");
    wait_turn_status(&scene, &reply_turn, af_core::turn::status::PROCESSED).await;
    assert_cancelled_timer_never_fires(&scene, &armed_cancel_timer).await;

    exercise_cli_schedule_lifecycle(cli_entry, state_dir.path(), &client, &scene, &tenant_token)
        .await;

    shutdown.cancel();
    runner.await.expect("runner joins").expect("runner clean");
    supervisor.shutdown().await;
    scene.cleanup().await;
}
