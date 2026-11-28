//! A task's workspace as its save reads it, held the way its sandbox holds
//! it.
//!
//! ```text
//!   files    exported into a stage on the host ─► the tree walked
//!   volume   quiesced: tenant code held, the guest flushed, one switch
//!            ─► the fixed chunks, a delta when the parent is the volume's own
//!   release  the volume told what the save committed; a stage is dropped
//! ```
//!
//! One save path a sandbox: an engine that keeps the workspace as a volume
//! saves a task's base, its increments and its final checkpoint as chunks, so
//! a task's chain never lists files over a volume's map.

use af_core::id::Uuid7;
use af_wire::durable_task::CheckpointPlan;
use afr_engine::{Quiesced, Sandbox, SnapshotFormat, Snapshots};

use super::Run;
use super::quiesce::{QuiesceSource, Quiescing, quiesce_sandbox, release};
use crate::recovery::{ChangeSource, Tree};
use crate::staging::Staged;
use crate::{Result, error};

/// Why a volume no quiesce could hold is not saved.
const UNHELD: &str = "the task's volume could not be held for its save";

/// One task save's hold on its sandbox's workspace.
pub(super) enum TaskWorkspace<'a> {
    /// The workspace exported into a stage, kept for as long as its tree
    /// is read.
    Files { _stage: Staged, tree: Tree },
    /// The sandbox's volume, its changed chunks fixed by a quiesce.
    Volume(Box<dyn Quiesced + 'a>),
}

impl<'a> TaskWorkspace<'a> {
    /// Holds `sandbox`'s workspace for one save of `run`'s task: exported
    /// whole, or quiesced against `parent`, the generation the volume was
    /// last saved or restored as.
    ///
    /// # Errors
    /// The export failed, or the volume could not be quiesced.
    pub(super) async fn hold(
        run: &'a Run<'_>,
        sandbox: &'a dyn Sandbox,
        parent: Option<&Uuid7>,
    ) -> Result<Self> {
        if !volume(sandbox) {
            let staged = run.lessee.staging.stage(sandbox.id())?;
            let disk_bytes = sandbox.granted().limits().disk_bytes;
            staged.export(sandbox.agent(), disk_bytes).await?;
            return Ok(Self::files(run, staged));
        }
        let spools = run.lessee.staging.root();
        let quiesce = afr_engine::quiesce_workspace(sandbox, spools, parent);
        match quiesce_sandbox(sandbox, quiesce).await? {
            Quiescing::Quiesced(quiesce) => Ok(Self::Volume(quiesce)),
            Quiescing::Skipped(_reason) => Err(error::capture_unavailable(UNHELD)),
        }
    }

    /// Holds `sandbox`'s workspace whole over `staged`, an export of it
    /// already taken: the export itself where the sandbox keeps files, a
    /// quiesce of its volume otherwise.
    ///
    /// # Errors
    /// The volume could not be quiesced.
    pub(super) async fn over(
        run: &'a Run<'_>,
        sandbox: &'a dyn Sandbox,
        staged: Staged,
    ) -> Result<Self> {
        if volume(sandbox) {
            drop(staged);
            return Self::hold(run, sandbox, None).await;
        }
        Ok(Self::files(run, staged))
    }

    fn files(run: &Run<'_>, staged: Staged) -> Self {
        let tree = Tree::new(staged.path().to_owned(), run.interrupt.clone());
        Self::Files {
            _stage: staged,
            tree,
        }
    }

    /// What the save reads its changes from.
    pub(super) fn source(&self) -> WorkspaceSource<'_> {
        match self {
            Self::Files { tree, .. } => WorkspaceSource::Tree(tree),
            Self::Volume(quiesce) => WorkspaceSource::Quiesce(QuiesceSource(&**quiesce)),
        }
    }

    /// Ends the hold. `saved` is the plan the save committed, which a
    /// volume's next save is then a delta on; with none, what the quiesce
    /// fixed counts as written again.
    pub(super) async fn release(self, saved: Option<&CheckpointPlan>) {
        let Self::Volume(quiesce) = self else {
            return;
        };
        let committed = saved.and_then(|plan| Uuid7::parse(&plan.checkpoint_id).ok());
        release(quiesce, committed.as_ref()).await;
    }
}

/// Whether `sandbox`'s engine keeps its workspace as a volume's chunks.
fn volume(sandbox: &dyn Sandbox) -> bool {
    sandbox.snapshots().map(Snapshots::format) == Some(SnapshotFormat::Blocks)
}

/// A held workspace read as the changes a publication consumes.
pub(super) enum WorkspaceSource<'a> {
    Tree(&'a Tree),
    Quiesce(QuiesceSource<'a>),
}

impl ChangeSource for WorkspaceSource<'_> {
    fn changes(&self) -> futures_util::stream::BoxStream<'_, Result<af_chunk_store::Change>> {
        match self {
            Self::Tree(tree) => tree.changes(),
            Self::Quiesce(quiesce) => quiesce.changes(),
        }
    }

    fn parent(&self) -> Option<&Uuid7> {
        match self {
            Self::Tree(tree) => tree.parent(),
            Self::Quiesce(quiesce) => quiesce.parent(),
        }
    }
}
