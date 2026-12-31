//! Injection points around the real gateway's assignment writer.
use super::{AssignMode, Result, RunnerConnection};

impl RunnerConnection {
    /// Inject a failed encoder after the gateway has committed an assignment.
    ///
    /// # Errors
    /// Returns the injected encoding failure or an earlier placement error.
    pub async fn fail_assignment_encoding(&self) -> Result<()> {
        self.services.fail_assignment_encoding().await
    }

    /// Drop the stream writers and run one assignment pass directly, provoking undelivered release.
    /// # Errors
    /// Propagates the undelivered enqueue failure after releasing the run.
    pub async fn assign_without_writers(&mut self) -> Result<()> {
        self.workers.shutdown().await;
        Box::pin(self.services.assign(AssignMode::Ordinary)).await?;
        Ok(())
    }
}
