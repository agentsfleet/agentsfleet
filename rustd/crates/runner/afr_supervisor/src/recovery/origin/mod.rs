//! A restored generation a volume still reads: each chunk fetched when the
//! guest first needs it, under a restore pin kept alive for as long as the
//! volume names the generation as its origin.
//!
//! ```text
//!   land_lazily   the engine rewinds the volume and keeps the origin ─► keep
//!   read(object)  pin live? ─► authorize that one object ─► GET ─► open ─► plaintext
//!   keep          while a volume holds the origin: renew the pin before it ends
//!                 once none does: release the pin
//!   a refusal     the origin ends: no later read is answered, so the volume
//!                 ends closed and the sandbox with it
//! ```
//!
//! A sandbox's volume outlives the restore that landed it, so the origin
//! owns what it reads through: a handle on the control plane, the run's
//! fence and the pin. The fence is the run's, so the daemon refuses a
//! renewal once the run is over; a sandbox that parks fills its volume
//! first, and then needs no origin.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use af_chunk_store::{BlockMap, ChunkSource, Stored, StoredBlocks};
use af_core::{clock, id::Uuid7};
use af_wire::durable_task::CheckpointPin;
use afr_engine::{Environment, SnapshotFormat, SnapshotRef};
use zeroize::Zeroizing;

use super::source::Landing;
use super::{Object, RENEW_WITHIN, Transfers};
use crate::{Result, error};

mod readers;

pub(super) use self::readers::{TaskReader, TurnReader};

const DETAIL_ENDED: &str = "checkpoint custody ended under the volume that reads it";
const DETAIL_CHANGED: &str = "checkpoint renewal changed native custody";
const DETAIL_OTHER: &str = "checkpoint restore asked for another checkpoint";
const DETAIL_VOLUME: &str = "the checkpoint maps a volume, not a tree of files";
const DETAIL_LANDED: &str = "the checkpoint would not restore into the sandbox";
/// The event a pin its origin could not keep is logged under.
const EVENT_ENDED: &str = "checkpoint_origin_ended";

/// What an origin asks the daemon for, on a plane of its own.
#[async_trait::async_trait]
pub(super) trait Reader: Send + Sync + fmt::Debug + 'static {
    /// The registration and link of the one object named, authorized under
    /// the reader's pin.
    async fn authorize(&self, object: &str) -> Result<Object>;

    /// Renews `pin`, and answers what it was renewed to.
    async fn renew(&self, pin: &CheckpointPin) -> Result<CheckpointPin>;

    /// Lets the pin go: nothing reads the generation any more.
    async fn release(&self);
}

/// One generation's map and the reader its chunks are fetched through.
pub(super) struct Origin<R> {
    checkpoint: Uuid7,
    generation: u64,
    map: BlockMap,
    reader: Arc<R>,
    pin: tokio::sync::Mutex<CheckpointPin>,
    transfers: Transfers,
    workspace: Uuid7,
    /// Set by a renewal that was refused: no later read is answered.
    ended: AtomicBool,
}

impl<R> fmt::Debug for Origin<R> {
    /// Only which checkpoint it reads: its reader holds a pin.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Origin")
            .field("checkpoint", &self.checkpoint)
            .finish_non_exhaustive()
    }
}

/// What an origin is made of beside its reader: the generation it maps, the
/// pin it reads under, and where its objects are opened.
pub(super) struct Mapped {
    pub(super) checkpoint: Uuid7,
    pub(super) generation: u64,
    pub(super) map: BlockMap,
    pub(super) pin: CheckpointPin,
    pub(super) transfers: Transfers,
    pub(super) workspace: Uuid7,
}

impl<R: Reader> Origin<R> {
    pub(super) fn new(mapped: Mapped, reader: R) -> Arc<Self> {
        Arc::new(Self {
            checkpoint: mapped.checkpoint,
            generation: mapped.generation,
            map: mapped.map,
            reader: Arc::new(reader),
            pin: tokio::sync::Mutex::new(mapped.pin),
            transfers: mapped.transfers,
            workspace: mapped.workspace,
            ended: AtomicBool::new(false),
        })
    }

    /// Proves the pin live, renewing it once it is within [`RENEW_WITHIN`]
    /// of its end. A renewal the daemon refuses, or one that names another
    /// pin or an earlier deadline, ends the origin.
    async fn live(&self) -> Result<()> {
        if self.ended.load(Ordering::Acquire) {
            return Err(error::config(DETAIL_ENDED));
        }
        let mut pin = self.pin.lock().await;
        if clock::elapsed(clock::now(), pin.expires_at) > RENEW_WITHIN {
            return Ok(());
        }
        let renewed = match self.reader.renew(&pin).await {
            Ok(renewed)
                if renewed.id == pin.id && renewed.operation_deadline >= pin.operation_deadline =>
            {
                Ok(renewed)
            }
            Ok(_changed) => Err(error::config(DETAIL_CHANGED)),
            Err(refused) => Err(refused),
        };
        match renewed {
            Ok(renewed) => {
                *pin = renewed;
                Ok(())
            }
            Err(refused) => {
                self.ended.store(true, Ordering::Release);
                let (error_code, event) = (refused.code().as_str(), EVENT_ENDED);
                tracing::warn!(checkpoint = %self.checkpoint, error_code, event);
                Err(refused)
            }
        }
    }

    /// How long until the pin is due its next renewal: until it is within
    /// [`RENEW_WITHIN`] of its end, or half of what it has left once it is.
    async fn until_due(&self) -> std::time::Duration {
        let left = clock::elapsed(clock::now(), self.pin.lock().await.expires_at);
        left.checked_sub(RENEW_WITHIN).unwrap_or(left / 2)
    }

    /// Keeps the pin alive for as long as something holds `origin`, a
    /// volume that names it, and releases the pin once nothing does.
    pub(super) fn keep(origin: &Arc<Self>) {
        let (held, reader) = (Arc::downgrade(origin), Arc::clone(&origin.reader));
        tokio::spawn(async move {
            loop {
                let Some(origin) = held.upgrade() else {
                    break;
                };
                let due = origin.until_due().await;
                drop(origin);
                tokio::time::sleep(due).await;
                let Some(origin) = held.upgrade() else {
                    break;
                };
                if origin.live().await.is_err() {
                    // The pin is gone, and with it every later read.
                    return;
                }
            }
            reader.release().await;
        });
    }
}

#[async_trait::async_trait]
impl<R: Reader> ChunkSource for Origin<R> {
    async fn tree(&self, _id: &Uuid7) -> af_chunk_store::Result<Stored> {
        Err(unavailable(&error::config(DETAIL_VOLUME)))
    }

    async fn blocks(&self, id: &Uuid7) -> af_chunk_store::Result<StoredBlocks> {
        if *id != self.checkpoint {
            return Err(unavailable(&error::config(DETAIL_OTHER)));
        }
        Ok(StoredBlocks {
            generation: self.generation,
            map: self.map.clone(),
        })
    }

    /// One chunk, under an authorization that names it alone.
    async fn read(&self, object: &str) -> af_chunk_store::Result<Zeroizing<Vec<u8>>> {
        let failed = |failure: crate::Error| unavailable(&failure);
        self.live().await.map_err(failed)?;
        let mut object = self.reader.authorize(object).await.map_err(failed)?;
        let bytes = self.transfers.download(&object).await.map_err(failed)?;
        let plaintext = af_chunk_store::open(&self.workspace, &mut object, bytes)?;
        Ok(Zeroizing::new(plaintext.expose().to_vec()))
    }
}

/// The source's answer to a failure of its own: the engine sees only that
/// it could not answer, under the failure's code.
fn unavailable(failure: &crate::Error) -> af_chunk_store::Error {
    af_chunk_store::unavailable(failure.code())
}

/// Lands the volume `origin` maps in `landing`'s sandbox, which keeps the
/// origin and reads each chunk when its guest first needs it, then keeps
/// the origin's pin alive. The engine first holds the checkpoint's
/// environment `taken` to the sandbox's.
///
/// # Errors
/// The engine's refusal; nothing keeps the pin then.
pub(super) async fn land_lazily<R: Reader>(
    origin: &Arc<Origin<R>>,
    taken: Environment,
    landing: Landing<'_>,
) -> Result<()> {
    let snapshot = SnapshotRef::new(
        origin.checkpoint.clone(),
        taken,
        origin.generation,
        SnapshotFormat::Blocks,
    );
    let source: Arc<dyn ChunkSource> = Arc::<Origin<R>>::clone(origin);
    let (sandbox, spools) = (landing.sandbox, landing.spools);
    afr_engine::restore_workspace_lazily(sandbox, spools, &snapshot, source)
        .await
        .map_err(|refused| error::boundary(DETAIL_LANDED, refused))?;
    Origin::keep(origin);
    Ok(())
}

#[cfg(test)]
mod tests;
