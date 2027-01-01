//! Read-only inspection and download wire types for a durable task's committed
//! workspace checkpoint.

use garde::Validate;
use serde::{Deserialize, Serialize};

use super::manifest::{CheckpointTier, relative_path};
use crate::durable_task::PATH_MAX_BYTES;

/// One workspace entry from a durable task's committed checkpoint manifest.
///
/// Private conversation `history_objects` are never exposed here.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DurableTaskFileEntry {
    /// Ordinary regular file whose bytes may be downloaded.
    File {
        /// Workspace-relative file path.
        path: String,
        /// Logical byte length.
        size_bytes: u64,
        /// Executable permission bit.
        executable: bool,
        /// Storage tier (`required` or `build_cache`).
        tier: CheckpointTier,
    },
    /// Workspace directory entry.
    Directory {
        /// Workspace-relative directory path.
        path: String,
    },
    /// Relative non-escaping symbolic link inside the workspace.
    Symlink {
        /// Workspace-relative symlink path.
        path: String,
        /// Relative symlink target inside the workspace.
        target: String,
    },
}

impl DurableTaskFileEntry {
    /// Workspace-relative path of this entry.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::File { path, .. } | Self::Directory { path } | Self::Symlink { path, .. } => path,
        }
    }
}

/// Paginated listing of workspace files captured in a durable task's latest
/// committed checkpoint.
///
/// When no readable checkpoint exists, `items` is empty and `total` is `null`.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskFilesResponse {
    /// Workspace-relative entries in sorted path order for this page.
    pub items: Vec<DurableTaskFileEntry>,
    /// Total workspace entries in the checkpoint, or `null` when unavailable.
    pub total: Option<u64>,
    /// Cursor for the next page, or `null` when this page reaches the end.
    pub next_cursor: Option<String>,
}

/// Query selecting one workspace-relative file from a durable task's committed
/// checkpoint on the tenant plane.
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct DurableTaskFileDownloadQuery {
    /// Workspace-relative file path from the durable task's file listing.
    #[garde(length(bytes, min = 1, max = PATH_MAX_BYTES), custom(relative_path))]
    pub path: String,
}

/// Runner-plane query listing one page of a same-fleet durable task's
/// committed checkpoint files under the calling run's active fence.
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct RunnerDurableTaskFilesQuery {
    /// Current native run fence.
    #[garde(range(max = i64::MAX.unsigned_abs()))]
    pub fencing_token: u64,
    /// Exclusive lower-bound workspace path from the previous page's `next_cursor`.
    #[serde(default)]
    #[garde(inner(length(bytes, min = 1, max = PATH_MAX_BYTES), custom(relative_path)))]
    pub starting_after: Option<String>,
    /// Page size bounded by the server's list page ceiling.
    #[serde(default)]
    #[garde(skip)]
    pub limit: Option<u32>,
}

/// Runner-plane query streaming one workspace file from a same-fleet durable
/// task's committed checkpoint under the calling run's active fence.
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct RunnerDurableTaskFileDownloadQuery {
    /// Current native run fence.
    #[garde(range(max = i64::MAX.unsigned_abs()))]
    pub fencing_token: u64,
    /// Workspace-relative file path from the durable task's file listing.
    #[garde(length(bytes, min = 1, max = PATH_MAX_BYTES), custom(relative_path))]
    pub path: String,
}
