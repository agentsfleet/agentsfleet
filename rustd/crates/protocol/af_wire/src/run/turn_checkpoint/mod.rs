//! Ordinary recovery belongs to an event and never impersonates a native task.

use crate::durable_task::CheckpointSandbox;
use crate::protocol::MESSAGE_BYTES_MAX;
use garde::Validate;
use serde::{Deserialize, Serialize};

/// Budget for the complete native command or response, including its envelope:
/// the reports stream's frame, which carries it.
#[derive(Debug, Clone, Copy, Validate)]
pub struct TurnMessageSize {
    /// Serialized payload bytes, excluding only the native length prefix.
    #[garde(range(min = 1, max = MESSAGE_BYTES_MAX))]
    pub bytes: usize,
}

mod command;
mod request;
mod response;
pub use command::{
    TurnCheckpointAbandon, TurnCheckpointAction, TurnCheckpointAdopt, TurnCheckpointAuthorize,
    TurnCheckpointBegin, TurnCheckpointCommand, TurnCheckpointCommit, TurnCheckpointObjects,
    TurnCheckpointPageRead, TurnCheckpointPageWrite, TurnCheckpointPinRelease,
    TurnCheckpointPinRenew, TurnCheckpointRead, TurnCheckpointRef, TurnCheckpointUploads,
    TurnPrivateRoot,
};
pub use request::TurnCheckpointRequest;
pub use response::{TurnCheckpointPlan, TurnCheckpointResponse, TurnCheckpointSaved};

/// The independently versioned private root format.
pub const TURN_CHECKPOINT_FORMAT: u32 = 2;
/// A page fits together with native correlation and authority fields.
// limit: FS07
pub const TURN_CHECKPOINT_PAGE_BYTES: usize = 512 * 1024;

/// Correlation includes the exact operation family as well as run and operation ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnCheckpointKind {
    /// Allocate a generation and writer pin.
    Begin,
    /// Register scoped immutable content.
    Objects,
    /// Freeze and verify upload representations.
    Uploads,
    /// Refresh scoped object transfer material.
    Authorize,
    /// Acknowledge immutable page bytes.
    PageWrite,
    /// Read a page through a live pin.
    PageRead,
    /// Extend custody within its original deadline.
    PinRenew,
    /// Release exact custody.
    PinRelease,
    /// Atomically publish matching files, root and folds.
    Commit,
    /// Pin and read the exact assigned descriptor.
    Read,
    /// Restamp only incorporated inputs under the new fence.
    Adopt,
    /// End a pending capture without publishing it.
    Abandon,
}

/// A canonical stored identifier; domain code converts it once to its native UUID type.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Validate)]
#[serde(transparent)]
pub struct CheckpointOperationId(
    #[garde(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    )]
    pub String,
);

/// An API-only run explicitly owns no workspace files.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TurnWorkspace {
    /// No sandbox was needed or built for this run.
    ApiOnly,
    /// A complete supported workspace captured under this toolbox, in this
    /// sandbox.
    Files {
        /// Verified host-local toolbox; its bytes are excluded from the snapshot.
        #[garde(length(bytes, min = 64, max = 64), pattern(r"^[0-9a-f]+$"))]
        toolbox_digest: String,
        /// The sandbox the files were taken in, which a restore lands them
        /// only in.
        #[garde(dive)]
        sandbox: CheckpointSandbox,
    },
}

/// Immutable compatibility witnesses from the issued run and its capture owner.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct TurnScope {
    /// Workspace containing the event and encrypted objects.
    #[garde(dive)]
    pub workspace_id: CheckpointOperationId,
    /// Fleet owning the stable event.
    #[garde(dive)]
    pub fleet_id: CheckpointOperationId,
    /// Stable root event across every replacement run.
    #[garde(dive)]
    pub turn_id: CheckpointOperationId,
    /// API-only or complete files; a building workspace has no saved variant.
    #[garde(dive)]
    pub workspace: TurnWorkspace,
}

/// Exact incorporated input membership; a sequence cursor alone proves no custody.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct FoldRef {
    /// Logical turn assigned and incorporated by the writer.
    #[garde(dive)]
    pub turn_id: CheckpointOperationId,
    /// Monotonic conversation position.
    #[garde(range(min = 1))]
    pub sequence: i64,
}

/// The latest human message and its original byte length, retained for task tools on restore.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct TaskSource {
    /// An ordinary checkpoint binds this to its head or latest incorporated turn.
    #[garde(skip)]
    pub turn_id: String,
    /// An assignment or fold carries this message inside a native frame.
    #[garde(range(max = MESSAGE_BYTES_MAX))]
    pub bytes: usize,
}

impl TurnScope {
    /// The optional task default names the newest incorporated message or the root turn before any fold.
    #[must_use]
    pub fn matches_task_source(&self, folds: &[FoldRef], source: Option<&TaskSource>) -> bool {
        let latest = folds.last().map_or(&self.turn_id, |fold| &fold.turn_id);
        source.is_none_or(|source| source.turn_id == latest.0)
    }
}

/// Assignments carry only this descriptor. A fenced read supplies private state and a pin.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct TurnResume {
    /// Immutable event-owned generation identity.
    #[garde(dive)]
    pub checkpoint_id: CheckpointOperationId,
    /// Allocated monotonically, including failed and retired generations.
    #[garde(range(min = 1, max = i64::MAX as u64))]
    pub generation: u64,
    /// Unsupported formats refuse before any model or tool call.
    #[garde(range(min = TURN_CHECKPOINT_FORMAT, max = TURN_CHECKPOINT_FORMAT))]
    pub format_version: u32,
    /// Scope the frozen files and private root authenticate.
    #[garde(dive)]
    pub scope: TurnScope,
    /// Digest of the complete ordered manifest.
    #[garde(length(bytes, min = 64, max = 64), pattern(r"^[0-9a-f]+$"))]
    pub manifest_root: String,
    /// Digest of the exact root bytes returned by the native reader.
    #[garde(length(bytes, min = 64, max = 64), pattern(r"^[0-9a-f]+$"))]
    pub history_digest: String,
}
