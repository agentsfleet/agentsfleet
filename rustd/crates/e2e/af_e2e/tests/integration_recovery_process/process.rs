//! Integration drill observations and graceful shutdown.
use super::{Checked, model::Model, worker::Worker};
use crate::e2e::Scenario;
use tokio::process::Command;

/// The event the fixture logs its own failure under, the reason beside it
/// (`agentsfleet_runner`'s `tests/recovery_process/main.rs`).
const FIXTURE_FAILED: &str = "recovery_fixture_failed";

impl Worker {
    /// Starts the fixture as a runner process of its own. Its Firecracker
    /// engine takes the host's egress lock for the life of the process
    /// (`afr_firewall::own_host`), so a second holder is refused at boot: a
    /// drill needs the host to itself, in a test process that boots no engine.
    pub(super) fn start(scene: &Scenario, token: &str, model: &Model) -> Checked<Self> {
        // The fixture is `agentsfleet_runner`'s binary, which the lane builds
        // first: it sits in the profile directory this test binary is built
        // under, at a depth that depends on Cargo's build-directory layout
        // (`deps/`, or `build/<package>/<hash>/out/`).
        const FIXTURE: &str = "agentsfleet-recovery-fixture";
        let test = std::env::current_exe()?;
        let binary = test
            .ancestors()
            .skip(1)
            .map(|directory| directory.join(FIXTURE))
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| {
                std::io::Error::other(format!("no {FIXTURE} above {}", test.display()))
            })?;
        Self::start_with(&binary, scene, token, model)
    }

    /// The runner's next model request. A runner that exits first fails the
    /// drill with its status and the failure it logged, and any failure prints
    /// everything the runner logged above it: the fixture's stderr is the only
    /// account of why a runner stopped or never asked.
    pub(super) async fn next(&mut self, model: &mut Model) -> Checked<super::model::Asked> {
        let result = tokio::select! {
            request = model.next() => request,
            status = self.child.wait() => {
                let status = status?;
                let log = self.log()?;
                let said = log
                    .lines()
                    .find(|line| line.contains(FIXTURE_FAILED))
                    .unwrap_or("it logged no failure of its own");
                Err(std::io::Error::other(format!(
                    "runner exited before the next model request: {status}: {said}"
                ))
                .into())
            }
        };
        if result.is_err() {
            self.tell()?;
        }
        result
    }

    /// Prints everything the runner logged, above a failure only its log
    /// accounts for: why it stopped, never asked, or took no save.
    #[expect(
        clippy::print_stderr,
        reason = "a failing drill prints its runner's log into the lane log, where the test harness shows it beside the failure"
    )]
    pub(super) fn tell(&self) -> Checked {
        eprintln!("the runner logged:\n{}", self.log()?);
        Ok(())
    }

    pub(super) async fn stop(mut self) -> Checked<String> {
        let pid = self
            .child
            .id()
            .ok_or_else(|| std::io::Error::other("runner exited early"))?;
        let status = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .await?;
        assert!(status.success());
        let status =
            tokio::time::timeout(std::time::Duration::from_secs(60), self.child.wait()).await??;
        let log = self.log()?;
        assert!(status.success(), "runner shutdown: {log}");
        Ok(log)
    }
}
