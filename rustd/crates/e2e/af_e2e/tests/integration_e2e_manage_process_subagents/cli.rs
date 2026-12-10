//! Built `agentsfleet` CLI invocation helpers for live end-to-end verification.
#![expect(
    clippy::expect_used,
    reason = "test support: built CLI invocation failures should surface loudly"
)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::Command;

const CLI_TIMEOUT: Duration = Duration::from_secs(45);

pub(super) async fn ensure_built_cli() -> (PathBuf, PathBuf) {
    crate::e2e_cli::ensure_built_cli().await.clone()
}

pub(super) fn seed_cli_state(state_dir: &Path, workspace_id: &str) {
    let payload = json!({
        "current_workspace_id": workspace_id,
        "items": [],
    });
    std::fs::write(
        state_dir.join("workspaces.json"),
        serde_json::to_string(&payload).expect("serialize workspaces state"),
    )
    .expect("write workspaces.json");
}

pub(super) async fn run_cli_json(
    bun: &Path,
    entrypoint: &Path,
    base_url: &str,
    api_key: &str,
    state_dir: &Path,
    args: &[&str],
) -> Value {
    let output = tokio::time::timeout(
        CLI_TIMEOUT,
        Command::new(bun)
            .arg(entrypoint)
            .args(args)
            .arg("--json")
            .env("AGENTSFLEET_API_URL", base_url)
            .env("AGENTSFLEET_API_KEY", api_key)
            .env("AGENTSFLEET_STATE_DIR", state_dir)
            .env("AGENTSFLEET_TELEMETRY_DISABLED", "1")
            .output(),
    )
    .await
    .expect("built CLI finishes before deadline")
    .expect("spawn built CLI");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "CLI {args:?} failed (status={}): stdout={stdout} stderr={stderr}",
        output.status
    );
    serde_json::from_str(stdout.trim())
        .unwrap_or_else(|err| panic!("CLI {args:?} invalid JSON ({err}): stdout={stdout}"))
}
