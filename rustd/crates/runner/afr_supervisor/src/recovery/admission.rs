//! Two file operations share one transfer pool across every worker on this runner.

use super::transfer::Transfers;
use crate::{Result, error};
use af_wire::durable_task::BuildCacheSettings;
use afr_agent::FileRecoveryPermit;
use parking_lot::Mutex;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
pub(crate) struct RecoveryResources {
    pub(crate) transfers: Transfers,
    pub(crate) build_cache: BuildCacheSettings,
    files: Arc<Semaphore>,
}

impl RecoveryResources {
    #[cfg(test)]
    pub(crate) fn new() -> Result<Self> {
        Self::configured(crate::config::RuntimePolicy::DEFAULT)
    }

    pub(crate) fn configured(policy: crate::config::RuntimePolicy) -> Result<Self> {
        Ok(Self {
            transfers: Transfers::new()?,
            build_cache: BuildCacheSettings::default(),
            files: Arc::new(Semaphore::new(
                policy.settings().max_concurrent_file_operations,
            )),
        })
    }

    /// Replaces the build-cache policy enforced during durable-task capture.
    pub(crate) fn with_build_cache(mut self, build_cache: BuildCacheSettings) -> Self {
        self.build_cache = build_cache;
        self
    }

    /// Replaces the presigned-transfer HTTP client (for pinned local HTTPS S3 fixtures).
    #[cfg(feature = "test-util")]
    pub(crate) fn with_transfers(mut self, transfers: Transfers) -> Self {
        self.transfers = transfers;
        self
    }

    pub(crate) fn try_file(&self) -> Option<FileRecoveryPermit> {
        Arc::clone(&self.files)
            .try_acquire_owned()
            .ok()
            .map(Arc::new)
    }

    pub(crate) async fn file(&self, stop: &CancellationToken) -> Result<FileRecoveryPermit> {
        tokio::select! {
            biased;
            () = stop.cancelled() => Err(error::config("file recovery stopped while waiting for capacity")),
            permit = Arc::clone(&self.files).acquire_owned() => {
                permit
                    .map(Arc::new)
                    .map_err(|source| error::boundary("file recovery admission closed", source))
            }
        }
    }
}

/// One file slot a run holds, gives back while it only waits on another
/// task, and takes again before it touches files.
#[derive(Debug)]
pub(crate) struct FileSlot<'a> {
    resources: &'a RecoveryResources,
    stop: &'a CancellationToken,
    held: Mutex<Option<FileRecoveryPermit>>,
}

impl<'a> FileSlot<'a> {
    /// Queues for one of `resources`' slots until `stop`.
    pub(crate) async fn take(
        resources: &'a RecoveryResources,
        stop: &'a CancellationToken,
    ) -> Result<Self> {
        let held = Mutex::new(Some(resources.file(stop).await?));
        Ok(Self {
            resources,
            stop,
            held,
        })
    }

    /// Gives the slot back to the host's other file work.
    pub(crate) fn release(&self) {
        drop(self.held.lock().take());
    }

    /// Holds a slot again, queueing behind the work that took it meanwhile,
    /// until the stop the slot was first taken under.
    pub(crate) async fn retake(&self) -> Result<()> {
        if self.held.lock().is_none() {
            let permit = self.resources.file(self.stop).await?;
            *self.held.lock() = Some(permit);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::Poll;

    #[tokio::test]
    async fn configured_single_file_slot_is_shared_until_its_last_owner_releases() -> Result<()> {
        let settings = garde::Unvalidated::new(crate::config::RuntimeSettings {
            max_concurrent_file_operations: 1,
            ..crate::config::RuntimeSettings::default()
        })
        .validate()?;
        let resources =
            RecoveryResources::configured(crate::config::RuntimePolicy::new(&settings))?;
        let first = resources.file(&CancellationToken::new()).await?;
        let writer = Arc::clone(&first);
        drop(first);
        assert!(resources.try_file().is_none());
        drop(writer);
        assert!(resources.try_file().is_some());
        Ok(())
    }

    #[tokio::test]
    async fn a_slot_given_back_frees_capacity_until_it_is_taken_again() -> Result<()> {
        let resources = RecoveryResources::new()?;
        let stop = CancellationToken::new();
        let _other = resources.file(&stop).await?;
        let slot = FileSlot::take(&resources, &stop).await?;
        assert!(resources.try_file().is_none());
        slot.release();
        slot.release();
        assert!(resources.try_file().is_some());
        slot.retake().await?;
        slot.retake().await?;
        assert!(resources.try_file().is_none());
        Ok(())
    }

    #[tokio::test]
    async fn required_work_queues_and_optional_work_skips_a_busy_runner() -> Result<()> {
        let resources = RecoveryResources::new()?;
        let stop = CancellationToken::new();
        let first = resources.file(&stop).await?;
        let second = resources.file(&stop).await?;
        let writer = Arc::clone(&first);
        drop(first);
        let queued = resources.file(&stop);
        tokio::pin!(queued);
        assert!(matches!(futures_util::poll!(&mut queued), Poll::Pending));
        assert!(resources.try_file().is_none());

        let cancelled = CancellationToken::new();
        let aborted = resources.file(&cancelled);
        tokio::pin!(aborted);
        assert!(matches!(futures_util::poll!(&mut aborted), Poll::Pending));
        cancelled.cancel();
        let Err(refusal) = aborted.await else {
            return Err(error::config("cancelled admission must refuse queued work"));
        };
        assert_eq!(
            refusal.code(),
            af_core::error_code::INTERNAL_OPERATION_FAILED
        );
        assert!(matches!(
            refusal.kind(),
            error::ErrorKind::Config { detail }
                if *detail == "file recovery stopped while waiting for capacity"
        ));

        drop(writer);
        let next = queued.await?;
        assert!(resources.try_file().is_none());
        drop((second, next));
        assert!(resources.try_file().is_some());
        Ok(())
    }
}
