//! Authenticate full root and land matching files through the sandbox's
//! engine before adopting inputs or starting the model.

use super::{NativeTurn, reading::TurnReading, session::TurnSession};
use crate::recovery::Lineage;
use crate::recovery::origin::{Mapped, Origin, TurnReader, land_lazily};
use crate::recovery::source::{Custody as _, Landing, format, land};
use crate::recovery::taken::environment;
use crate::{Result, error};
use af_core::id::Uuid7;
use af_wire::run::{
    CheckpointOperationId, RunPayload, TurnCheckpointPinRelease, TurnCheckpointRead,
    TurnCheckpointRef, TurnCheckpointSaved, TurnWorkspace,
};
use afr_agent::TurnRecovery;
use afr_engine::SnapshotFormat;
use garde::Validate as _;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

impl NativeTurn<'_> {
    pub(crate) async fn restore(
        &mut self,
        assignment: &RunPayload<'_>,
        workspace: TurnWorkspace,
        landing: Option<Landing<'_>>,
        stop: &CancellationToken,
    ) -> Result<Option<TurnRecovery>> {
        let Some(descriptor) = &assignment.turn_resume else {
            return Ok(None);
        };
        if !same_toolbox(&descriptor.scope.workspace, &workspace)
            || matches!(workspace, TurnWorkspace::Files { .. }) != landing.is_some()
        {
            return Err(error::config(
                "ordinary restore has no matching actual workspace",
            ));
        }
        let saved = self
            .command(TurnCheckpointRead {
                descriptor: Box::new(descriptor.clone()),
            })
            .await?;
        let reference = TurnCheckpointRef {
            checkpoint_id: saved.descriptor.checkpoint_id.clone(),
            pin_id: CheckpointOperationId(saved.pin.id.clone()),
        };
        // The recorded workspace names the sandbox the files were taken in:
        // the engine, not this check, refuses landing them in any other.
        let workspace = saved.descriptor.scope.workspace.clone();
        let checked = async {
            validate(&saved, assignment, &workspace)?;
            if let (
                Some(landing),
                TurnWorkspace::Files {
                    toolbox_digest,
                    sandbox,
                },
            ) = (landing, &workspace)
            {
                let mut session = TurnSession::new(
                    self,
                    &saved.descriptor.scope,
                    reference.clone(),
                    saved.pin.clone(),
                    stop,
                )?;
                let mut reading = TurnReading {
                    session: &mut session,
                    chain: &saved.chain,
                    pages: &saved.page_ids,
                    digest: &saved.descriptor.manifest_root,
                };
                let checkpoint = Uuid7::parse(&saved.descriptor.checkpoint_id.0)?;
                let taken = environment(toolbox_digest, sandbox);
                let generation = saved.descriptor.generation;
                if format(landing.sandbox) == SnapshotFormat::Blocks {
                    // A volume lands at once and reads on: the reader pin
                    // stays with the origin its volume keeps.
                    let volume = reading.volume().await?;
                    let mapped = Mapped {
                        checkpoint: checkpoint.clone(),
                        generation,
                        map: volume.blocks.map(),
                        pin: session.pin.clone(),
                        transfers: session.transfers.clone(),
                        workspace: session.workspace.clone(),
                    };
                    let reader = TurnReader {
                        plane: self.plane.clone(),
                        run: self.run.clone(),
                        fence: self.fence,
                        reference: reference.clone(),
                        namespace: session.namespace.clone(),
                    };
                    land_lazily(&Origin::new(mapped, reader), taken, landing).await?;
                    return Ok(Some(Lineage::of_blocks(
                        checkpoint,
                        &volume.blocks,
                        volume.pages,
                    )));
                }
                land(reading, (checkpoint, generation), taken, landing).await?;
            } else {
                require_empty_manifest(&saved)?;
            }
            Ok::<_, crate::Error>(None)
        }
        .await;
        let checked = match checked {
            Ok(_landed) if stop.is_cancelled() => {
                Err(error::config("ordinary restore ended before adoption"))
            }
            landed => landed,
        };
        let origin = match checked {
            Ok(origin) => origin,
            Err(failure) => {
                let _cleanup = self
                    .command(TurnCheckpointPinRelease {
                        checkpoint: reference,
                    })
                    .await;
                return Err(failure);
            }
        };
        // A volume's origin holds the reader pin; any other restore read
        // everything, and lets it go.
        let held = origin.is_some();
        let adopted = self.adopt(assignment, *saved, workspace, held).await?;
        self.publication.resume(origin);
        Ok(Some(adopted))
    }
}

/// Whether `recorded` and `actual` both hold files on one toolbox, or both
/// none: the sandbox each names is the engine's to compare.
fn same_toolbox(recorded: &TurnWorkspace, actual: &TurnWorkspace) -> bool {
    match (recorded, actual) {
        (TurnWorkspace::ApiOnly, TurnWorkspace::ApiOnly) => true,
        (
            TurnWorkspace::Files { toolbox_digest, .. },
            TurnWorkspace::Files {
                toolbox_digest: actual,
                ..
            },
        ) => toolbox_digest == actual,
        (TurnWorkspace::ApiOnly, TurnWorkspace::Files { .. })
        | (TurnWorkspace::Files { .. }, TurnWorkspace::ApiOnly) => false,
    }
}

fn require_empty_manifest(saved: &TurnCheckpointSaved) -> Result<()> {
    let empty = af_crypto::checkpoint_digest::manifest_root(std::iter::empty::<(&str, &str)>());
    if !saved.page_ids.is_empty() || saved.descriptor.manifest_root != empty {
        return Err(error::config(
            "API-only recovery unexpectedly contains files",
        ));
    }
    Ok(())
}

fn validate(
    saved: &TurnCheckpointSaved,
    assignment: &RunPayload<'_>,
    workspace: &TurnWorkspace,
) -> Result<()> {
    saved.validate()?;
    let proof = TurnRecovery {
        descriptor: saved.descriptor.clone(),
        history: Zeroizing::new(saved.root.history.as_bytes().to_vec()),
        adopted: saved.folds.clone(),
        workspace: workspace.clone(),
    };
    proof
        .validate_for(assignment)
        .map_err(|source| error::boundary("ordinary root validation refused restore", source))
}
