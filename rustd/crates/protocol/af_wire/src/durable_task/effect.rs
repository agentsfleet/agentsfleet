//! Immutable native publication requests and recoverable effect receipts.

use std::time::Duration;

use super::DecisionDurableTaskVersion;
use garde::Validate;
use serde::{Deserialize, Serialize};

/// How long an authority to publish lasts before it lapses. The daemon rebuilds
/// the change within it, and gives GitHub as long to write one.
// limit: DT09
pub const PUBLICATION_TIME: Duration = Duration::from_secs(90);

/// Complete content for one supported regular-file change.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct DurableTaskFileChange {
    /// Canonical relative Git path; no Git metadata.
    #[garde(length(bytes, min = 1, max = super::PATH_MAX_BYTES), custom(file_path))]
    pub path: String,
    /// Standard base64 contents; null deletes a regular file.
    #[garde(skip)]
    pub contents: Option<String>,
}

/// The supervisor has tested this exact tree against the recorded expected head.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct DurableTaskEffectInput {
    /// Stable identity; a lost acknowledgement must reuse this operation.
    #[garde(length(bytes, min = 36, max = 36), pattern(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-7[0-9a-fA-F]{3}-[89aAbB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$"))]
    pub operation_id: String,
    /// Current thread fence.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Current selected task and generation.
    #[garde(dive)]
    pub durable_task: DecisionDurableTaskVersion,
    /// Accepted originating action item.
    #[garde(length(bytes, min = 36, max = 36), pattern(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-7[0-9a-fA-F]{3}-[89aAbB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$"))]
    pub source_item_id: String,
    /// Every accepted current-task input through this cursor was considered.
    #[garde(skip)]
    pub covered_input_sequence: u64,
    /// Exact native old head; GitHub compares it atomically during publication.
    #[garde(length(bytes, min = 40, max = 40), pattern(r"^[0-9a-f]{40}$"))]
    pub expected_head: String,
    /// Git tree actually tested in the isolated workspace.
    #[garde(length(bytes, min = 40, max = 40), pattern(r"^[0-9a-f]{40}$"))]
    pub tested_tree: String,
    /// Complete changes, bounded natively by their decoded bytes.
    #[garde(length(min = 1), dive)]
    pub changes: Vec<DurableTaskFileChange>,
}

/// Native publication state, retained independently of a runner response.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DurableTaskEffectState {
    /// Durable intent, with no authorized ref mutation yet.
    Prepared,
    /// The native publisher may have issued its single ref mutation.
    Issued,
    /// GitHub commit, parent and tested tree have been verified.
    Confirmed,
    /// A remote write needs authoritative reconciliation.
    Unknown,
    /// Native preflight or remote history proved this operation could not publish.
    Refused,
}

impl DurableTaskEffectState {
    /// Native stored spelling matches this shared wire vocabulary.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Prepared => "prepared",
            Self::Issued => "issued",
            Self::Confirmed => "confirmed",
            Self::Unknown => "unknown",
            Self::Refused => "refused",
        }
    }
}

/// No token is exposed in this receipt, and of a remote response only GitHub's
/// own sentence about a change it refused.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskEffect {
    /// Native effect `UUIDv7` discoverable after replacement-worker recovery.
    pub effect_id: String,
    /// Task-local publication order, independent of response delivery.
    pub ordinal: u64,
    /// Native state.
    pub state: DurableTaskEffectState,
    /// Recorded expected branch head.
    pub expected_head: String,
    /// Verified candidate tree.
    pub tested_tree: String,
    /// Confirmed commit only after native readback.
    pub commit: Option<String>,
    /// Exact accepted PR URL.
    pub pull_request_url: String,
    /// Why a publication just refused wrote nothing, as the fleet and a person
    /// read it. A later read of the same receipt does not repeat it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
}

/// Fenced task-local effect pagination after a saved recovery watermark.
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct DurableTaskEffectsQuery {
    /// Current run fence.
    #[garde(skip)]
    pub fencing_token: u64,
    /// Selected current task.
    #[garde(length(bytes, min = 36, max = 36))]
    pub durable_task_id: String,
    /// Checkpoint's last confirmed effect.
    #[serde(default)]
    #[garde(skip)]
    pub ordinal_after: u64,
    /// Last native ordinal returned by the preceding page.
    #[garde(inner(length(chars, min = 1, max = af_validate::TEXT_MAX_CHARS)))]
    pub starting_after: Option<String>,
    /// Maximum effects in one response.
    #[serde(default = "default_limit")]
    #[garde(range(min = 1))]
    pub limit: u32,
}

/// Ordered complete effect recovery page.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Serialize, Deserialize)]
pub struct DurableTaskEffectsPage {
    /// Includes unresolved and newly confirmed publications.
    pub effects: Vec<DurableTaskEffect>,
    /// Native ordinal cursor when more rows remain.
    pub next_cursor: Option<String>,
}

/// Current run proof for an individual publication read.
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct DurableTaskEffectQuery {
    /// Current fleet-thread fence.
    #[garde(skip)]
    pub fencing_token: u64,
}

const fn default_limit() -> u32 {
    50
}

fn file_path<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    if value.contains('\\') || value.chars().any(char::is_control) {
        return Err(garde::Error::new("unsupported publication path"));
    }
    for part in value.split('/') {
        if matches!(part, "" | "." | "..")
            || part.eq_ignore_ascii_case(".git")
            || part.eq_ignore_ascii_case(".gitmodules")
        {
            return Err(garde::Error::new("unsupported publication path"));
        }
    }
    Ok(())
}
