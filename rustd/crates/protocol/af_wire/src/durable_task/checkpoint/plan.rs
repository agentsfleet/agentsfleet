//! Native plans, renewable pins and manifest publication.

use crate::durable_task::DecisionDurableTaskVersion;
use crate::runner::SandboxEngine;
use garde::Validate;
use serde::{Deserialize, Serialize};

/// A verified base is retained separately from task recovery pointers.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointMode {
    /// Save an independently retained repository base without private task history.
    RetainBase,
    /// Save task recovery state as an overlay on its retained base, when present.
    Incremental,
}

impl CheckpointMode {
    /// Canonical native category.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RetainBase => "retain_base",
            Self::Incremental => "incremental",
        }
    }
}

/// The sandbox a checkpoint's files were taken in. A restore lands them only
/// in a sandbox of the same engine and guest agent image.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointSandbox {
    /// The engine that built it.
    #[garde(skip)]
    pub engine: SandboxEngine,
    /// The SHA-256 of the image its guest agent booted from; absent when the
    /// engine names none.
    #[garde(inner(custom(super::digest)))]
    pub guest_agent_digest: Option<String>,
}

/// Allocate immutable page identities before capture uploads.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointPlanInput {
    /// Existing fleet-thread authority.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Retry identity; replay returns this exact plan.
    #[garde(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    )]
    pub operation_id: String,
    /// Current objective version.
    #[garde(dive)]
    pub durable_task: DecisionDurableTaskVersion,
    /// Initial retained source or an incremental logical state.
    #[garde(skip)]
    pub mode: CheckpointMode,
    /// The generation this plan's pages are a delta against: the task's
    /// current checkpoint. Absent for a full manifest.
    #[garde(inner(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    ))]
    pub parent: Option<String>,
    /// An already verified base; omitted for repository-free tasks.
    #[garde(inner(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    ))]
    pub base_id: Option<String>,
    /// Captured repository head; an incremental plan can use an older retained base.
    #[garde(inner(length(bytes, min = 40, max = 40), pattern(r"^[0-9a-f]{40}$")))]
    pub commit_oid: Option<String>,
    /// Restore format, independently checked by the daemon: only the format
    /// this build writes is read.
    #[garde(range(min = super::CHECKPOINT_FORMAT, max = super::CHECKPOINT_FORMAT))]
    pub format_version: u32,
    /// Pinned host-local toolbox, excluded from checkpoint bytes.
    #[garde(custom(super::digest))]
    pub toolbox_digest: String,
    /// The sandbox the files were taken in; absent for a task that ran with
    /// none.
    #[garde(dive)]
    pub sandbox: Option<CheckpointSandbox>,
    /// Ordered page identities to allocate.
    #[garde(range(min = 1, max = i32::MAX.unsigned_abs()))]
    pub page_count: u32,
    /// The most this save's unique new chunks upload: each uncompressed, with
    /// its authentication tag and its stored form's byte.
    /// The daemon refuses it above its ceiling for the save's mode and
    /// records it as the plan's upload budget. Bounded by its Postgres
    /// `BIGINT` column.
    #[garde(range(max = i64::MAX.unsigned_abs()))]
    pub new_bytes: u64,
    /// Expanded logical state, independent of deduplication. Bounded by its
    /// Postgres `BIGINT` column.
    #[garde(range(max = i64::MAX.unsigned_abs()))]
    pub logical_bytes: u64,
    /// Expanded entries, checked again against complete pages. Bounded by its
    /// Postgres `INTEGER` column.
    #[garde(range(max = i32::MAX.unsigned_abs()))]
    pub entry_count: u32,
}

/// One capture or restore operation, renewed without extending its deadline.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
pub struct CheckpointPin {
    /// Native pin identity.
    #[garde(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    )]
    pub id: String,
    /// Compare-and-swap version for renewal.
    #[garde(range(min = 1, max = i64::MAX as u64))]
    pub resource_version: u64,
    /// Hard operation deadline.
    #[serde(with = "crate::instant")]
    #[garde(skip)]
    pub operation_deadline: jiff::Timestamp,
    /// Current liveness deadline.
    #[serde(with = "crate::instant")]
    #[garde(skip)]
    pub expires_at: jiff::Timestamp,
}

/// Native recovery descriptor, bounded independently of manifest size.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointPlan {
    /// Native task-bound plan.
    pub checkpoint_id: String,
    /// Checkpoint ordering, distinct from the task generation.
    pub generation: u64,
    /// The generation this plan's pages are a delta against; absent for a
    /// full manifest.
    pub parent: Option<String>,
    /// Every generation the delta resolves through, its full manifest first
    /// and `parent` last; empty for a full manifest.
    pub chain: Vec<CheckpointLink>,
    /// Retained base identity when present.
    pub base_id: Option<String>,
    /// Base or incremental state.
    pub mode: CheckpointMode,
    /// Repository identity selected by native task authority.
    pub repository: String,
    /// Required restore format.
    pub format_version: u32,
    /// Host-local toolbox compatibility.
    pub toolbox_digest: String,
    /// The sandbox the files were taken in, which a restore lands them only
    /// in; absent for a task that ran with none.
    pub sandbox: Option<CheckpointSandbox>,
    /// Complete ordered pages; never an unbounded inline manifest.
    pub page_ids: Vec<String>,
    /// Verified retained base pages, read through the same scoped page resource.
    pub base_page_ids: Vec<String>,
    /// Ordered retained-base root, checked before overlaying local changes.
    pub base_manifest_root: Option<String>,
    /// Exact base commit, independent of a later published branch head.
    pub base_commit_oid: Option<String>,
    /// Absent until native verification commits.
    pub manifest_root: Option<String>,
    /// History state bound to the same file generation.
    pub history_digest: Option<String>,
    /// Inputs actually incorporated in this state.
    pub covered_input_sequence: u64,
    /// Confirmed outcomes incorporated in this state.
    pub effect_watermark: u64,
    /// Deadline established once when the plan is created.
    #[serde(with = "crate::instant")]
    pub expires_at: jiff::Timestamp,
    /// Current writer/reader pin.
    pub pin: CheckpointPin,
    /// Immutable plan replay.
    pub replayed: bool,
}

/// One generation of a delta chain, as a restore reads it: its ordered pages
/// and the root they hash to.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointLink {
    /// The generation.
    #[garde(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    )]
    pub checkpoint_id: String,
    /// Its ordered pages.
    #[garde(inner(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    ))]
    pub page_ids: Vec<String>,
    /// The canonical ordered page-root digest its commit recorded.
    #[garde(custom(super::digest))]
    pub manifest_root: String,
}

/// Versioned reader/writer renewal.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointPinInput {
    /// Existing run fence.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Current task version.
    #[garde(dive)]
    pub durable_task: DecisionDurableTaskVersion,
    /// Existing pin version.
    #[garde(range(min = 1))]
    pub resource_version: u64,
}

/// Commit only after complete pages and registered objects verify.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointCommitInput {
    /// Existing run fence.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Current task version.
    #[garde(dive)]
    pub durable_task: DecisionDurableTaskVersion,
    /// Current writer pin.
    #[garde(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    )]
    pub pin_id: String,
    /// Canonical ordered page-root digest.
    #[garde(custom(super::digest))]
    pub manifest_root: String,
    /// Complete compatible conversation digest.
    #[garde(custom(super::digest))]
    pub history_digest: String,
    /// Inputs included in the saved state.
    #[garde(skip)]
    pub covered_input_sequence: u64,
    /// Confirmed effects incorporated locally, never merely observed remotely.
    #[garde(skip)]
    pub effect_watermark: u64,
    /// Objects of this plan whose bound PUT the runner saw accepted. The
    /// commit records `verified_at` for these. It refuses any object the
    /// generation names that has none.
    #[garde(inner(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    ))]
    pub uploaded: Vec<String>,
}

/// Supervisor-only read purpose.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointTransferPurpose {
    /// Register and upload objects under the current checkpoint writer pin.
    Upload,
    /// Read a committed checkpoint under renewable restoration custody.
    Restore,
}

/// The run fence a restore-pin release proves; the pin is in the path.
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointPinReleaseQuery {
    /// Current run fence.
    #[garde(skip)]
    pub fencing_token: u64,
}

/// Current authority for bounded manifest/object reads.
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CheckpointReadQuery {
    /// Current run fence.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Current restore pin.
    #[garde(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    )]
    pub pin_id: String,
    /// Ordered object cursor.
    #[garde(inner(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
    ))]
    pub starting_after: Option<String>,
}
