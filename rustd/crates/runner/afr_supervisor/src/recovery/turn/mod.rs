//! Ordinary roots use native event-owned commands, without a synthetic task identity.

mod capture;
#[cfg(test)]
mod once_tests;
mod publication;
mod reading;
#[cfg(test)]
mod reading_tests;
mod restore;
mod session;

use crate::recovery::Lineage;
use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::run::{
    CheckpointOperationId, RunPayload, TurnCheckpointAdopt, TurnCheckpointPinRelease,
    TurnCheckpointRef, TurnCheckpointRequest, TurnCheckpointSaved, TurnWorkspace,
};
use afr_agent::TurnRecovery;
use zeroize::Zeroizing;

use crate::{
    Result,
    client::{ControlPlane, TurnCommand},
    error,
};

#[derive(Debug)]
pub(crate) struct NativeTurn<'a> {
    pub(crate) plane: &'a ControlPlane,
    pub(crate) run: &'a Uuid7,
    pub(crate) fence: u64,
    transfers: &'a super::Transfers,
    publication: publication::Publication,
    /// Whether the save in hand is optional: each command then goes once.
    once: bool,
}

impl<'a> NativeTurn<'a> {
    pub(crate) fn new(
        plane: &'a ControlPlane,
        run: &'a Uuid7,
        fence: u64,
        transfers: &'a super::Transfers,
    ) -> Self {
        Self {
            plane,
            run,
            fence,
            transfers,
            publication: publication::Publication::default(),
            once: false,
        }
    }

    /// The generation a quiesce may read only what changed since: the head, when
    /// this run's own save committed it and holds the tree it resolves to.
    pub(crate) fn parent(&self) -> Option<&Uuid7> {
        let lineage = self.publication.lineage.as_ref()?;
        // The generation this run last committed, or, before it commits
        // one, the generation its sandbox's volume was restored from.
        let head = match self.publication.head.as_ref() {
            Some(head) => Uuid7::parse(&head.checkpoint_id.0).ok()?,
            None => self.publication.restored.clone()?,
        };
        (*lineage.head() == head).then(|| lineage.head())
    }

    /// The lineage of the generation a restore landed as a volume, which
    /// the turn that saves next takes with [`NativeTurn::resume`].
    pub(crate) fn restored(&self) -> Option<&Lineage> {
        self.publication.lineage.as_ref()
    }

    /// Takes the lineage a restore of this run's sandbox left, so the next
    /// save is a delta on the restored generation.
    pub(crate) fn resume(&mut self, restored: Lineage) {
        if self.publication.lineage.is_none() && self.publication.head.is_none() {
            self.publication.resume(Some(restored));
        }
    }

    fn request<R: TurnCheckpointRequest>(&self, request: R) -> Result<TurnCommand<R>> {
        Ok(TurnCommand::new(
            self.fence,
            CheckpointOperationId(Entropy::new().uuid7(clock::now())?.to_string()),
            request,
        ))
    }

    /// Sends `request` under a fresh operation and answers its own response.
    pub(crate) async fn command<R: TurnCheckpointRequest>(
        &self,
        request: R,
    ) -> Result<R::Response> {
        let command = self.request(request)?;
        if self.once {
            return self.plane.turn_checkpoint_once(self.run, &command).await;
        }
        self.plane.turn_checkpoint(self.run, &command).await
    }

    async fn adopt(
        &self,
        assignment: &RunPayload<'_>,
        saved: TurnCheckpointSaved,
        workspace: TurnWorkspace,
        held: bool,
    ) -> Result<TurnRecovery> {
        let reference = TurnCheckpointRef {
            checkpoint_id: saved.descriptor.checkpoint_id.clone(),
            pin_id: CheckpointOperationId(saved.pin.id),
        };
        let result = async {
            let mut recovered = TurnRecovery {
                descriptor: saved.descriptor,
                history: Zeroizing::new(saved.root.history.into_bytes()),
                adopted: saved.folds,
                workspace,
            };
            recovered.validate_for(assignment).map_err(|source| {
                error::boundary("ordinary root validation refused restore", source)
            })?;
            let adopted = self
                .command(TurnCheckpointAdopt {
                    checkpoint: reference.clone(),
                })
                .await?;
            if adopted != recovered.adopted {
                return Err(error::config(
                    "turn adoption changed saved input membership",
                ));
            }
            recovered.adopted = adopted;
            Ok(recovered)
        }
        .await;
        // A pin a volume's origin reads under stays, and is released by the
        // origin once the volume holds every chunk.
        let released = match (held, &result) {
            (true, Ok(_)) => Ok(()),
            _release => {
                self.command(TurnCheckpointPinRelease {
                    checkpoint: reference,
                })
                .await
            }
        };
        match (result, released) {
            (Ok(recovered), Ok(())) => Ok(recovered),
            (Err(failure), _) | (Ok(_), Err(failure)) => Err(failure),
        }
    }
}
