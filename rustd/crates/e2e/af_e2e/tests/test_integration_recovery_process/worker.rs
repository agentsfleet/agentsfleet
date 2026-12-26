//! Each worker has its own address space, log and disposable local storage.

use super::{Checked, model::Model};
use crate::e2e::Scenario;
use std::{path::Path, process::Stdio};
use tokio::process::{Child, Command};

/// The prefix of the CI bucket's variables, which stay with the daemon.
///
/// By prefix rather than by `custody`'s names, so the recovery bench that reuses
/// this file needs no storage module.
pub(super) const STORAGE_KNOB_PREFIX: &str = "AGENTSFLEET_R2_CI_";

/// The file in a worker's home that takes everything its process writes to
/// stderr, which is where the fixture logs.
const RUNNER_LOG: &str = "runner.log";

pub(super) struct Worker {
    pub(super) child: Child,
    pub(super) home: tempfile::TempDir,
}

impl Worker {
    pub(super) fn start_with(
        binary: &Path,
        scene: &Scenario,
        token: &str,
        model: &Model,
    ) -> Checked<Self> {
        use afr_supervisor::config::{
            ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME, ENV_STREAM_CA, ENV_STREAM_URL,
        };
        // A failed cohort keeps diagnostics; kill() explicitly removes completed workers.
        let home = tempfile::Builder::new()
            .prefix("afr-recovery-")
            .disable_cleanup(true)
            .tempdir_in("/tmp")?;
        let log = std::fs::File::create(home.path().join(RUNNER_LOG))?;
        let mut command = Command::new(binary);
        // A runner holds no storage credential: it moves checkpoint bytes
        // only through the daemon's presigned transfers.
        for (knob, _) in std::env::vars_os() {
            if knob.to_string_lossy().starts_with(STORAGE_KNOB_PREFIX) {
                command.env_remove(knob);
            }
        }
        let child = command
            .arg("--model-address")
            .arg(model.address.to_string())
            .arg("--model-root")
            .arg(model.root())
            .env(ENV_API_URL, &scene.base)
            .env(ENV_RUNNER_TOKEN, token)
            .env(ENV_STORAGE_HOME, home.path())
            .env(
                ENV_STREAM_CA,
                agentsfleetd::test_util::runner_stream::root_file(),
            )
            .env(
                ENV_STREAM_URL,
                format!(
                    "https://localhost:{}",
                    scene.booted.runner_stream_address.port()
                ),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log))
            .kill_on_drop(true)
            .spawn()?;
        Ok(Self { child, home })
    }

    pub(super) async fn kill(mut self) -> Checked<String> {
        self.child.kill().await?;
        let log = self.log()?;
        self.home.close()?;
        Ok(log)
    }

    /// Everything the worker's process has logged so far.
    pub(super) fn log(&self) -> Checked<String> {
        Ok(std::fs::read_to_string(self.home.path().join(RUNNER_LOG))?)
    }
}
