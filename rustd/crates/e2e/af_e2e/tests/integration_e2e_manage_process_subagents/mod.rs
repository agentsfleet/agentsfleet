//! Live end-to-end verification of `run_command`/`manage_process`, parallel
//! read-only tool execution, zero-token `EventWait`, cross-turn `share`-mode
//! async subagents with overlay handback, built `agentsfleet` CLI observation,
//! and shared wallet usage rollup.
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test target: end-to-end assertions fail loudly with diagnostics"
)]

mod cli;
mod local_engine;
mod verify;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use afr_engine::{HostProbe, REQUIRED_CONTROLLERS};
use afr_supervisor::config::{
    ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME, ENV_STREAM_CA, ENV_STREAM_URL,
};
use agentsfleetd::supervisor::Supervisor;
use guffbolt::Chunk;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::e2e::{Scenario, scenario_with_provider};
use crate::e2e_seed_keys::seed_tenant_key;
use crate::fake_model::{Asked, FakeModel, call, say};
use crate::integration_tenant_registry::{mint_tenant_token, provider_granting};

use self::cli::{ensure_built_cli, run_cli_json, seed_cli_state};
use self::local_engine::LocalGuestEngine;
use self::verify::{
    assert_cli_logs, assert_cli_steer_events, assert_wallet_and_subagent_rollup, configure_runner,
    settle_initial_turn, wait_final_summary,
};

const ROLE_A: &str = "Refactor A";
const ROLE_B: &str = "Refactor B";
const FINAL_SUMMARY: &str = "Verified merged overlays from Refactor A and Refactor B.";

fn is_subagent(asked: &Asked) -> bool {
    asked.instructions.contains("## Subagent role")
}

fn orchestrator(asked: &Asked) -> Vec<Chunk> {
    if is_subagent(asked) {
        return child_script(asked);
    }
    let last_user = asked.user.last().map_or("", String::as_str);
    if last_user.contains("[Source: subagent]") {
        return wakeup_script(asked);
    }
    root_turn_script(asked)
}

fn child_script(asked: &Asked) -> Vec<Chunk> {
    let prompt = asked.user.first().map_or("", String::as_str);
    let (path, content, reply) = if prompt.contains("module_a") {
        (
            "module_a.txt",
            "refactored-by-A\n",
            "Module A refactored cleanly.",
        )
    } else {
        (
            "module_b.txt",
            "refactored-by-B\n",
            "Module B refactored cleanly.",
        )
    };
    if asked.results.is_empty() {
        vec![call(
            "w1",
            "file_write",
            json!({"path": path, "content": content}),
        )]
    } else {
        vec![say(reply)]
    }
}

fn root_turn_script(asked: &Asked) -> Vec<Chunk> {
    let saw_exit = asked
        .user
        .iter()
        .any(|u| u.contains("[ProcessEvent: Exited]"));
    if asked.results.is_empty() {
        vec![
            call("r1", "file_read", json!({"path": "module_a.txt"})),
            call("r2", "file_read", json!({"path": "module_b.txt"})),
        ]
    } else if asked.results.len() == 2 {
        vec![call(
            "cmd1",
            "run_command",
            json!({
                "command_line": "sleep 0.25; printf build-e2e-ok",
                "wait_ms_before_async": 40
            }),
        )]
    } else if !saw_exit {
        vec![say("Build running in background; waiting reactively.")]
    } else if asked.results.len() == 3 {
        vec![
            call("list1", "manage_process", json!({"action": "list"})),
            call(
                "sub1",
                "invoke_subagent",
                json!({
                    "type_name": "coder",
                    "role": ROLE_A,
                    "prompt": "Refactor module_a.txt to refactored-by-A.",
                    "workspace": "share"
                }),
            ),
            call(
                "sub2",
                "invoke_subagent",
                json!({
                    "type_name": "coder",
                    "role": ROLE_B,
                    "prompt": "Refactor module_b.txt to refactored-by-B.",
                    "workspace": "share"
                }),
            ),
        ]
    } else {
        vec![say(
            "Background build passed; delegated Refactor A and Refactor B.",
        )]
    }
}

fn wakeup_script(asked: &Asked) -> Vec<Chunk> {
    if asked.results.is_empty() {
        return vec![
            call("wr1", "file_read", json!({"path": "module_a.txt"})),
            call("wr2", "file_read", json!({"path": "module_b.txt"})),
        ];
    }
    let combined = asked.results.join("\n");
    if combined.contains("refactored-by-A") && combined.contains("refactored-by-B") {
        vec![say(FINAL_SUMMARY)]
    } else {
        vec![say("Awaiting remaining subagent overlay.")]
    }
}

fn spawn_local_runner(
    scene: &Scenario,
    home: &std::path::Path,
    engine: LocalGuestEngine,
    model: FakeModel,
    shutdown: CancellationToken,
) -> tokio::task::JoinHandle<afr_supervisor::Result<()>> {
    let home_dir = home.to_string_lossy().into_owned();
    let stream_origin = format!(
        "https://localhost:{}",
        scene.booted.runner_stream_address.port()
    );
    let root = agentsfleetd::test_util::runner_stream::root_file()
        .to_string_lossy()
        .into_owned();
    let env = af_core::env::MapEnv::from_pairs([
        (ENV_API_URL, scene.base.as_str()),
        (ENV_STREAM_URL, stream_origin.as_str()),
        (ENV_STREAM_CA, root.as_str()),
        (ENV_RUNNER_TOKEN, scene.token.as_str()),
        (ENV_STORAGE_HOME, home_dir.as_str()),
    ]);
    let (config, storage) = afr_supervisor::boot(&env).expect("runner env boots");
    let network = af_egress::Network::new().expect("egress network");
    let agent = afr_agent::Loop::new(afr_tools::Catalog::hosted(Arc::new(network)), model);
    let probe = HostProbe {
        cgroup_controllers: REQUIRED_CONTROLLERS.map(str::to_owned).to_vec(),
        kvm: af_wire::runner::Kvm::Absent,
        toolbox_filesystem: true,
        workspace_direct_io: None,
        egress: false,
    };
    tokio::spawn(async move {
        afr_supervisor::run(
            &config,
            storage,
            Box::new(engine),
            Box::new(agent),
            probe,
            shutdown,
        )
        .await
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_e2e_manage_process_and_async_subagent_orchestration() {
    let (bun, cli_entry) = ensure_built_cli().await;
    let mut supervisor = Supervisor::new();
    let provider = provider_granting("fleet:read fleet:write").await;
    let scene = scenario_with_provider(&mut supervisor, Some(&provider)).await;
    settle_initial_turn(&scene).await;
    configure_runner(&scene, 4).await;
    let api_key = mint_tenant_token();
    seed_tenant_key(&scene.booted, &scene.tenant, &api_key, scene.seeded_at).await;

    let engine = LocalGuestEngine::new();
    let active_sandboxes = Arc::clone(&engine.active_sandboxes);
    let (model, transcript) = FakeModel::deciding(orchestrator);
    let home = tempfile::tempdir().expect("runner home");
    let cli_state = tempfile::tempdir().expect("cli state");
    seed_cli_state(cli_state.path(), scene.workspace.as_str());
    let shutdown = CancellationToken::new();
    let runner = spawn_local_runner(&scene, home.path(), engine, model, shutdown.clone());

    let steer = run_cli_json(
        &bun,
        &cli_entry,
        &scene.base,
        &api_key,
        cli_state.path(),
        &[
            "fleet",
            "steer",
            scene.fleet.as_str(),
            "Run background build and refactor modules A and B",
        ],
    )
    .await;
    assert_cli_steer_events(&steer);

    wait_final_summary(&scene).await;
    let logs = run_cli_json(
        &bun,
        &cli_entry,
        &scene.base,
        &api_key,
        cli_state.path(),
        &["fleet", "logs", scene.fleet.as_str()],
    )
    .await;
    assert_cli_logs(&logs);
    assert_wallet_and_subagent_rollup(&scene).await;

    let asked = transcript.asked();
    assert!(
        asked
            .iter()
            .all(|a| !a.results.iter().any(|r| r.contains("Stop polling"))),
        "zero polling turns expected"
    );

    shutdown.cancel();
    runner
        .await
        .expect("runner joins")
        .expect("runner exits cleanly");
    assert_eq!(
        active_sandboxes.load(Ordering::SeqCst),
        0,
        "zero leaked sandboxes"
    );
    supervisor.shutdown().await;
    scene.cleanup().await;
}
