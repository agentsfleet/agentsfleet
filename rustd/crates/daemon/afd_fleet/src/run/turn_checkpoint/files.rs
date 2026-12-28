//! A concrete file operation owns ordinary authority before storage or object locks.

use af_wire::{durable_task::CheckpointTransferPurpose, run::TurnCheckpointRef};
use sqlx::PgConnection;

use super::{
    TurnCheckpointRefusal, TurnRun, allocation,
    guard::{self, TurnRunGuard},
    pins::{self, Pin},
    row::Plan,
};
use crate::{Result, run::Runs};

pub(super) struct FileOwner<'a> {
    pub owner: TurnRunGuard<'a>,
    pub plan: Plan,
    pub pin: Pin,
    pub namespace: String,
    purpose: CheckpointTransferPurpose,
}

impl<'a> FileOwner<'a> {
    pub(super) async fn lock(
        runs: &Runs,
        connection: &'a mut PgConnection,
        presented: TurnRun<'_>,
        reference: &TurnCheckpointRef,
        purpose: CheckpointTransferPurpose,
    ) -> Result<Self> {
        let mut owner = TurnRunGuard::lock(runs, connection, presented).await?;
        let head = allocation::head(&mut owner).await?;
        let plan = Plan::load(&mut owner, &guard::id(&reference.checkpoint_id)?).await?;
        let pin = pins::exact(&mut owner, reference).await?;
        let kind = match purpose {
            CheckpointTransferPurpose::Upload => super::WRITER,
            CheckpointTransferPurpose::Restore => super::READER,
        };
        if !plan.has_workspace || !pin.belongs(&owner, kind) || plan.abandoned {
            return Err(TurnCheckpointRefusal::Conflict.into());
        }
        match purpose {
            CheckpointTransferPurpose::Upload
                if plan.ready
                    || plan.owner_run_id != owner.current.id
                    || plan.owner_fence != owner.current.fence =>
            {
                return Err(TurnCheckpointRefusal::Conflict.into());
            }
            CheckpointTransferPurpose::Restore
                if !plan.ready || head.as_ref() != Some(&plan.id) =>
            {
                return Err(TurnCheckpointRefusal::Conflict.into());
            }
            _ => {}
        }
        let checked_at = pin.checked_at;
        let namespace = format!("turn:{}", owner.current.turn_id);
        let locked = Self {
            owner,
            plan,
            pin,
            namespace,
            purpose,
        };
        locked.check_live(checked_at)?;
        Ok(locked)
    }

    fn check_live(&self, now: jiff::Timestamp) -> Result<()> {
        let now = self.owner.check_live(now)?;
        if !self.pin.live(now)
            || self.purpose == CheckpointTransferPurpose::Upload && self.plan.expires_at <= now
        {
            return Err(TurnCheckpointRefusal::Conflict.into());
        }
        Ok(())
    }

    pub(super) async fn commit(mut self) -> Result<()> {
        let now = self.owner.fresh().await?;
        self.check_live(now)?;
        self.owner.commit_checked().await
    }

    pub(super) async fn commit_checked(self, checked_at: jiff::Timestamp) -> Result<()> {
        self.check_live(checked_at)?;
        self.owner.commit_checked().await
    }
}

pub(super) fn public_failure(fault: crate::Error) -> crate::Error {
    use af_core::error_code;
    let authenticated_state = matches!(fault.kind(), crate::error::ErrorKind::Entropy { source }
        if source.is_open_failed() || source.is_malformed_envelope() || source.is_mac_mismatch());
    let reason = match fault.code() {
        _ if authenticated_state => TurnCheckpointRefusal::Incompatible,
        error_code::DURABLE_TASK_LIMIT_EXHAUSTED => TurnCheckpointRefusal::Limit,
        error_code::DURABLE_TASK_STORAGE_UNAVAILABLE => TurnCheckpointRefusal::Unavailable,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE => TurnCheckpointRefusal::Incompatible,
        error_code::DURABLE_TASK_REPLAY_CONFLICT | error_code::DURABLE_TASK_STALE_STATE => {
            TurnCheckpointRefusal::Conflict
        }
        _ => return fault,
    };
    crate::error::ErrorKind::TurnCheckpointFailure {
        reason,
        context: "private file custody",
        source: Box::new(fault),
    }
    .into()
}
