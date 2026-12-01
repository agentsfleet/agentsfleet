//! Public native wait observations, independent of model assessments.

use serde::{Deserialize, Serialize};

/// One check run on the observed head, from any app (Actions, Vercel, Greptile).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskCheck {
    /// GitHub's check run identity.
    pub id: u64,
    /// The check's name as GitHub shows it.
    pub name: String,
    /// The app that posted it, by slug, such as `github-actions` or `vercel`.
    pub app: String,
    /// Recorded provider status: `queued`, `in_progress` or `completed`.
    pub status: String,
    /// Recorded provider conclusion; absent until completed.
    pub conclusion: Option<String>,
}

/// Current native dependency; reading it launches no remote checks.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskDependency {
    /// Whether this observation still owns an unconsumed, uncancelled wait.
    pub active: bool,
    /// Exact branch head this wait observes.
    pub head: String,
    /// Check runs observed on the head when the wait was armed.
    pub checks: Vec<DurableTaskCheck>,
    /// Time the native wait was updated; not a fresh provider observation time.
    #[serde(with = "crate::instant")]
    pub updated_at: jiff::Timestamp,
}
