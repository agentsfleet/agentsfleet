//! The capture future outlives a cancelled, panicking or vanished agent caller.
//!
//! One publication runs per owner: a save holds the owner's one permit from
//! its pause until its commit answers, and a boundary that finds the permit
//! taken skips without pausing.

use std::sync::{Arc, OnceLock};

use afr_agent::{Publication, RecoveryBoundarySink, RecoverySave, RecoverySkip, RecoverySnapshot};
use afr_engine::Sandbox;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::{Run, recovery::State, recovery_capture::Quiescence};
use crate::{error, recovery::RecoveryResources, report::Ending};

#[derive(Debug)]
struct Job {
    snapshot: RecoverySnapshot,
    reply: oneshot::Sender<afr_agent::Result<RecoverySave>>,
    /// The owner's one publication, held until this save's commit answers.
    publishing: OwnedSemaphorePermit,
}

/// A file run cannot claim API-only state while its workspace is building.
#[derive(Debug, Clone, Copy)]
pub(super) enum Workspace<'a> {
    ApiOnly,
    Building {
        cell: &'a OnceLock<Box<dyn Sandbox>>,
        recovery: &'a OnceLock<State>,
    },
}

#[derive(Debug)]
pub(super) struct Sink<'a> {
    jobs: mpsc::Sender<Job>,
    publishing: Arc<Semaphore>,
    workspace: Workspace<'a>,
    resources: &'a RecoveryResources,
    /// Where the run's waits on its saves are counted apart from the model's.
    timeline: &'a super::segments::Timeline,
}

#[async_trait::async_trait]
impl RecoveryBoundarySink for Sink<'_> {
    fn workspace(&self) -> Result<af_wire::run::TurnWorkspace, RecoverySkip> {
        match self.workspace {
            Workspace::ApiOnly => Ok(af_wire::run::TurnWorkspace::ApiOnly),
            Workspace::Building { cell, .. } => {
                let sandbox = cell.get().ok_or(RecoverySkip::WorkspaceBuilding)?;
                crate::recovery::Taken::turn_workspace(sandbox.environment())
                    .ok_or(RecoverySkip::Unavailable)
            }
        }
    }

    fn try_reserve(
        &self,
        task: bool,
    ) -> Result<Option<afr_agent::FileRecoveryPermit>, RecoverySkip> {
        match self.workspace {
            Workspace::ApiOnly if !task => return Ok(None),
            Workspace::Building { cell, .. } if cell.get().is_none() => {
                return Err(RecoverySkip::WorkspaceBuilding);
            }
            Workspace::ApiOnly | Workspace::Building { .. } => {}
        }
        self.resources
            .try_file()
            .map(Some)
            .ok_or(RecoverySkip::BusyStorage)
    }

    async fn save(&self, snapshot: RecoverySnapshot) -> afr_agent::Result<RecoverySave> {
        let Ok(publishing) = Arc::clone(&self.publishing).try_acquire_owned() else {
            return Ok(RecoverySave::Skipped(RecoverySkip::BusyPublication));
        };
        let (reply, receive) = oneshot::channel();
        self.jobs
            .send(Job {
                snapshot,
                reply,
                publishing,
            })
            .await
            .map_err(|source| {
                afr_agent::Error::checkpoint(error::boundary("capture owner closed", source))
            })?;
        receive.await.map_err(|source| {
            afr_agent::Error::checkpoint(error::boundary("capture owner lost its reply", source))
        })?
    }

    fn spent(&self, saving: std::time::Duration) {
        self.timeline.saving(saving);
    }
}

pub(super) struct BoundaryOwner<'a, 'run> {
    pub(super) run: &'a Run<'run>,
    pub(super) workspace: Workspace<'a>,
    pub(super) stop: CancellationToken,
    jobs: mpsc::Receiver<Job>,
    pub(super) turn: crate::recovery::NativeTurn<'a>,
    /// The tree the task's checkpoint resolves to, when this run's own save
    /// committed it; a turn's lives with its head in `turn`.
    pub(super) lineage: Option<crate::recovery::Lineage>,
}

impl<'a, 'run> BoundaryOwner<'a, 'run> {
    pub(super) fn new(run: &'a Run<'run>, workspace: Workspace<'a>) -> (Sink<'a>, Self) {
        let (send, jobs) = mpsc::channel(1);
        (
            Sink {
                jobs: send,
                publishing: Arc::new(Semaphore::new(1)),
                workspace,
                resources: &run.lessee.recovery,
                timeline: &run.timeline,
            },
            Self {
                run,
                turn: crate::recovery::NativeTurn::new(
                    &run.lessee.plane,
                    &run.ids.run,
                    run.payload.fencing_token,
                    &run.lessee.recovery.transfers,
                ),
                workspace,
                stop: run.interrupt.child_token(),
                jobs,
                lineage: None,
            },
        )
    }

    /// Serves the run's saves beside `work` until it ends: how it ended, and
    /// the tree of the task's last save this run committed, which its final
    /// checkpoint is a delta on.
    pub(super) async fn beside(
        mut self,
        work: impl Future<Output = Ending> + Send,
    ) -> (Ending, Option<crate::recovery::Lineage>) {
        tokio::pin!(work);
        let ending = loop {
            tokio::select! {
                biased;
                ending = &mut work => break ending,
                job = self.jobs.recv() => {
                    let Some(job) = job else { break work.await };
                    // Erased, so the run's future names no save's type.
                    let served: std::pin::Pin<Box<dyn Future<Output = Option<Ending>> + Send + '_>> =
                        Box::pin(self.serve(job, &mut work));
                    if let Some(ending) = served.await {
                        break ending;
                    }
                }
            }
        };
        self.jobs.close();
        self.stop.cancel();
        while let Ok(job) = self.jobs.try_recv() {
            let _gone = job
                .reply
                .send(Ok(RecoverySave::Skipped(RecoverySkip::Unavailable)));
        }
        (ending, self.lineage)
    }

    /// Quiesces under the pause and answers the run, then publishes beside it;
    /// the run's ending, when it ended meanwhile. Dropping the reply's
    /// receiver never drops the save, and the run's end waits for the
    /// publication rather than cancelling it.
    async fn serve(
        &mut self,
        job: Job,
        work: &mut std::pin::Pin<&mut (impl Future<Output = Ending> + Send)>,
    ) -> Option<Ending> {
        let Job {
            snapshot,
            reply,
            publishing,
        } = job;
        let stop = self.stop.clone();
        // Poll work too: its stop grace can end while the quiesce waits.
        let (quiesced, ended) = {
            let mut quiesce = Box::pin(self.quiesce(snapshot));
            tokio::select! {
                biased;
                quiesced = &mut quiesce => (quiesced, None),
                ending = work.as_mut() => {
                    stop.cancel();
                    (quiesce.await, Some(ending))
                }
            }
        };
        let publish = match quiesced {
            Quiescence::Answered(saved) => {
                let _gone = reply.send(saved);
                return ended;
            }
            Quiescence::Publish(publish) => publish,
        };
        let (receipt, publication) = Publication::channel();
        let _gone = reply.send(Ok(RecoverySave::Publishing(publication)));
        let (published, ended, wait) = join_publication(self.publish(publish), work, ended).await;
        if !matches!(&published, Ok(RecoverySave::Skipped(_))) {
            let run_id = self.run.ids.run.as_str();
            let wait_ms = af_core::clock::saturating_millis(wait);
            tracing::info!(event = "checkpoint_publication_joined", run_id, wait_ms);
        }
        let _gone = receipt.send(published);
        drop(publishing);
        ended
    }
}

/// Time only the outstanding publication after the run has ended.
async fn join_publication<T, U>(
    published: impl Future<Output = T>,
    work: &mut std::pin::Pin<&mut impl Future<Output = U>>,
    ended: Option<U>,
) -> (T, Option<U>, std::time::Duration) {
    let mut published = Box::pin(published);
    let ending = if let Some(value) = ended {
        value
    } else {
        tokio::select! {
            biased;
            saved = &mut published => return (saved, None, std::time::Duration::ZERO),
            ending = work.as_mut() => ending,
        }
    };
    let started = tokio::time::Instant::now();
    let saved = published.await;
    (saved, Some(ending), started.elapsed())
}

#[cfg(test)]
#[path = "recovery_boundary_tests.rs"]
mod tests;
