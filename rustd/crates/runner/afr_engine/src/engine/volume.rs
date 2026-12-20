//! A run's workspace as a save reads it: held still for an instant, quiesced,
//! then read back after tenant code runs on.
//!
//! ```text
//!   pause ─► quiesce_under(parent) ─► resume   tenant code held only for it
//!                │
//!                └─► changes(quiesce) ─► …publication… ─► release(quiesce, committed)
//! ```
//!
//! [`quiesce_paused`] is the only way to a [`Resumed`] quiesce, and it resumes before
//! it returns, so whatever reads a quiesce's changes, registers or uploads them
//! runs after tenant code is free again: publishing under the pause does not
//! compile. [`quiesce`] holds the quiesce and its volume together as
//! [`Quiesced`], which is what a sandbox's snapshots hand a publication.

use af_chunk_store::Change;
use af_core::id::Uuid7;
use futures_util::stream::BoxStream;

use crate::error::Result;

/// Proof that tenant code is held still: only [`quiesce_paused`] makes one, and
/// only [`WorkspaceVolume::quiesce_under`] takes one.
#[derive(Debug, Clone, Copy)]
pub struct Paused(());

/// A quiesce taken under a pause that has since ended.
#[derive(Debug)]
pub struct Resumed<P>(P);

impl<P> Resumed<P> {
    /// What the quiesce holds.
    pub const fn quiesce(&self) -> &P {
        &self.0
    }

    /// The quiesce itself, for the volume that releases it.
    pub fn into_quiesce(self) -> P {
        self.0
    }
}

/// What a pause did to take one quiesce: the work that grows with the workspace
/// and the work that grows only with what changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PausedWork {
    /// The entries whose identity the quiesce read.
    pub entries: u64,
    /// The bytes of what changed that the quiesce copied.
    pub changed_bytes: u64,
}

/// A workspace a save reads in two steps: what changed is fixed under a pause,
/// and read only after the pause ends.
#[async_trait::async_trait]
pub trait WorkspaceVolume: Send + Sync {
    /// What one quiesce holds until it is released.
    type Quiesce: Send + Sync;

    /// Holds tenant code still; returns once nothing of the tenant's can
    /// write the workspace until [`WorkspaceVolume::resume`].
    ///
    /// # Errors
    /// The hold could not be taken; nothing is held.
    async fn pause(&self) -> Result<()>;

    /// Fixes what changed since `parent`, the generation the last committed
    /// quiesce published, or since nothing; returns once no later write can
    /// change what the quiesce reads.
    ///
    /// # Errors
    /// The quiesce could not be taken; nothing of it is kept.
    async fn quiesce_under(&self, paused: &Paused, parent: Option<&Uuid7>)
    -> Result<Self::Quiesce>;

    /// Lets tenant code run on.
    ///
    /// # Errors
    /// The hold could not be ended: tenant code may still be held.
    async fn resume(&self) -> Result<()>;

    /// What `quiesce` fixed: each changed entry, each followed by its changed
    /// chunks, and a removal for each path `parent` held that is gone. Read
    /// as often as a publication needs; every read yields the same changes.
    fn changes<'a>(&'a self, quiesce: &'a Resumed<Self::Quiesce>) -> BoxStream<'a, Result<Change>>;

    /// What the pause did to take `quiesce`.
    fn paused_work(&self, quiesce: &Resumed<Self::Quiesce>) -> PausedWork;

    /// The generation `quiesce`'s changes are the difference from: the `parent`
    /// it was taken against, or none when its changes are the whole
    /// workspace, as a quiesce with no record of `parent` reads it.
    fn parent<'a>(&self, quiesce: &'a Resumed<Self::Quiesce>) -> Option<&'a Uuid7>;

    /// Ends `quiesce`. `committed` names the generation the daemon answered the
    /// commit of, so the next quiesce against it reads only what changed since
    /// this one; none keeps the last committed quiesce's record.
    ///
    /// # Errors
    /// What the quiesce held could not be removed.
    async fn release(
        &self,
        quiesce: Resumed<Self::Quiesce>,
        committed: Option<&Uuid7>,
    ) -> Result<()>;
}

/// Pauses tenant code, quiesces `volume` against `parent` and resumes it, whether
/// or not the quiesce was taken.
///
/// # Errors
/// The pause, the quiesce or the resume failed. A failed resume drops the quiesce: a
/// workspace tenant code may still be held over is never published.
pub async fn quiesce_paused<V: WorkspaceVolume + ?Sized>(
    volume: &V,
    parent: Option<&Uuid7>,
) -> Result<Resumed<V::Quiesce>> {
    volume.pause().await?;
    let quiesced = volume.quiesce_under(&Paused(()), parent).await;
    if let Err(resume_err) = volume.resume().await {
        if let Ok(held) = quiesced {
            let _released = volume.release(Resumed(held), None).await;
        }
        return Err(resume_err);
    }
    quiesced.map(Resumed)
}

/// A workspace held still once, then let run on: what a publication reads,
/// after the fleet resumed, and releases once the daemon or the store
/// answered its commit.
#[async_trait::async_trait]
pub trait Quiesced: Send + Sync {
    /// What the hold fixed, as [`WorkspaceVolume::changes`] reads it.
    fn changes(&self) -> BoxStream<'_, Result<Change>>;

    /// The generation the changes are the difference from, when they are.
    fn parent(&self) -> Option<&Uuid7>;

    /// What the pause did.
    fn paused_work(&self) -> PausedWork;

    /// Ends the hold, naming the generation its publication committed.
    ///
    /// # Errors
    /// What it held could not be removed.
    async fn release(self: Box<Self>, committed: Option<&Uuid7>) -> Result<()>;
}

/// A quiesce of `V`, taken under a pause that has ended, read as [`Quiesced`].
pub struct QuiescedVolume<V: WorkspaceVolume> {
    volume: V,
    quiesce: Resumed<V::Quiesce>,
}

impl<V: WorkspaceVolume> std::fmt::Debug for QuiescedVolume<V> {
    /// A quiesce holds tenant content, so only that it is one is told.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuiescedVolume").finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl<V: WorkspaceVolume> Quiesced for QuiescedVolume<V> {
    fn changes(&self) -> BoxStream<'_, Result<Change>> {
        self.volume.changes(&self.quiesce)
    }

    fn parent(&self) -> Option<&Uuid7> {
        self.volume.parent(&self.quiesce)
    }

    fn paused_work(&self) -> PausedWork {
        self.volume.paused_work(&self.quiesce)
    }

    async fn release(self: Box<Self>, committed: Option<&Uuid7>) -> Result<()> {
        let Self { volume, quiesce } = *self;
        volume.release(quiesce, committed).await
    }
}

/// Pauses `volume`, quiesces it against `parent` and resumes it, as
/// [`quiesce_paused`] does, and hands it back held for its publication.
///
/// # Errors
/// As [`quiesce_paused`].
pub async fn quiesce<V: WorkspaceVolume>(
    volume: V,
    parent: Option<&Uuid7>,
) -> Result<QuiescedVolume<V>> {
    let quiesce = quiesce_paused(&volume, parent).await?;
    Ok(QuiescedVolume { volume, quiesce })
}

/// A borrowed volume is that volume, so one owner can hold a workspace still
/// for each of several saves.
#[async_trait::async_trait]
impl<V: WorkspaceVolume + ?Sized> WorkspaceVolume for &V {
    type Quiesce = V::Quiesce;

    async fn pause(&self) -> Result<()> {
        (**self).pause().await
    }

    async fn quiesce_under(
        &self,
        paused: &Paused,
        parent: Option<&Uuid7>,
    ) -> Result<Self::Quiesce> {
        (**self).quiesce_under(paused, parent).await
    }

    async fn resume(&self) -> Result<()> {
        (**self).resume().await
    }

    fn changes<'a>(&'a self, quiesce: &'a Resumed<Self::Quiesce>) -> BoxStream<'a, Result<Change>> {
        (**self).changes(quiesce)
    }

    fn paused_work(&self, quiesce: &Resumed<Self::Quiesce>) -> PausedWork {
        (**self).paused_work(quiesce)
    }

    fn parent<'a>(&self, quiesce: &'a Resumed<Self::Quiesce>) -> Option<&'a Uuid7> {
        (**self).parent(quiesce)
    }

    async fn release(
        &self,
        quiesce: Resumed<Self::Quiesce>,
        committed: Option<&Uuid7>,
    ) -> Result<()> {
        (**self).release(quiesce, committed).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    struct ResumeFails {
        released: AtomicBool,
    }

    #[async_trait::async_trait]
    impl WorkspaceVolume for ResumeFails {
        type Quiesce = ();

        async fn pause(&self) -> Result<()> {
            Ok(())
        }

        async fn quiesce_under(&self, _paused: &Paused, _parent: Option<&Uuid7>) -> Result<()> {
            Ok(())
        }

        async fn resume(&self) -> Result<()> {
            Err(std::io::Error::other("resume failed").into())
        }

        fn changes<'a>(&'a self, _quiesce: &'a Resumed<()>) -> BoxStream<'a, Result<Change>> {
            Box::pin(futures_util::stream::empty())
        }

        fn paused_work(&self, _quiesce: &Resumed<()>) -> PausedWork {
            PausedWork::default()
        }

        fn parent<'a>(&self, _quiesce: &'a Resumed<()>) -> Option<&'a Uuid7> {
            None
        }

        async fn release(&self, _quiesce: Resumed<()>, _committed: Option<&Uuid7>) -> Result<()> {
            self.released.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    #[tokio::test]
    async fn quiesce_paused_releases_quiesce_when_resume_fails() {
        let volume = ResumeFails {
            released: AtomicBool::new(false),
        };
        assert!(quiesce_paused(&volume, None).await.err().is_some());
        assert!(volume.released.load(Ordering::SeqCst));
    }
}
