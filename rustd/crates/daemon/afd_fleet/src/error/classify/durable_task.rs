//! Task state and resource tags retain their native kinds.

use super::super::{Error, ErrorKind};
use crate::durable_task::DurableTaskRefusal;

impl Error {
    /// The state that refused a task operation: the lifecycle state observed
    /// under the lock that refused a control, or a repository base's when it
    /// is still being saved or was retired unsaved.
    #[must_use]
    pub const fn durable_task_current_state(&self) -> Option<&'static str> {
        match &self.inner.kind {
            ErrorKind::DurableTaskControlConflict { state }
            | ErrorKind::DurableTaskControlTurn { state, .. } => Some(state.as_str()),
            ErrorKind::DurableTaskRefused {
                reason: DurableTaskRefusal::BasePending,
            } => Some(DurableTaskRefusal::BASE_SAVING),
            ErrorKind::DurableTaskRefused {
                reason: DurableTaskRefusal::BaseRetired,
            } => Some(DurableTaskRefusal::BASE_RETIRED),
            ErrorKind::DurableTaskStorageSigning { .. }
            | ErrorKind::DurableTaskStorageSigningParameters { .. }
            | ErrorKind::DurableTaskStorageRequest { .. }
            | ErrorKind::DurableTaskStorage { .. }
            | ErrorKind::DurableTaskRemote { .. }
            | ErrorKind::DurableTaskRemoteStatus { .. }
            | ErrorKind::DurableTaskRemoteCooldown { .. }
            | ErrorKind::DecisionRequest { .. }
            | ErrorKind::DecisionDeadline { .. }
            | ErrorKind::DurableTaskReadTimeout { .. }
            | ErrorKind::DurableTaskStatementCancelled { .. }
            | ErrorKind::TurnWrite { .. }
            | ErrorKind::DurableTaskDocument { .. }
            | ErrorKind::DurableTaskState { .. }
            | ErrorKind::UsageCount { .. }
            | ErrorKind::DurableTaskCounter { .. }
            | ErrorKind::DurableTaskPrecondition { .. }
            | ErrorKind::DurableTaskRefused { .. }
            | ErrorKind::FleetRefused { .. }
            | ErrorKind::SubagentRefused { .. }
            | ErrorKind::UploadRefused { .. }
            | ErrorKind::TurnCheckpointRefused { .. }
            | ErrorKind::TurnCheckpointFailure { .. }
            | ErrorKind::Context { .. }
            | ErrorKind::Triggers { .. }
            | ErrorKind::Cron { .. }
            | ErrorKind::Datastore { .. }
            | ErrorKind::Runner { .. }
            | ErrorKind::Approval { .. }
            | ErrorKind::Credential { .. }
            | ErrorKind::Billing { .. }
            | ErrorKind::Query { .. }
            | ErrorKind::RowMalformed { .. }
            | ErrorKind::Events { .. }
            | ErrorKind::Outbound { .. }
            | ErrorKind::Rejected { .. }
            | ErrorKind::Mint { .. }
            | ErrorKind::Entropy { .. }
            | ErrorKind::ConfigUnreadable { .. }
            | ErrorKind::FleetRowUnreadable
            | ErrorKind::VaultDataInvalid
            | ErrorKind::SequenceCorrupt
            | ErrorKind::PostureCorrupt
            | ErrorKind::StaleFence
            | ErrorKind::RunNotFound
            | ErrorKind::RunLost
            | ErrorKind::RunCancelled
            | ErrorKind::RenewalNoCredits
            | ErrorKind::MessageNoChannel
            | ErrorKind::Scrub { .. }
            | ErrorKind::IntegrationNotConnected
            | ErrorKind::MintUnconfigured
            | ErrorKind::GithubReconnectRequired
            | ErrorKind::GithubMintFailed
            | ErrorKind::ConnectorReconnectRequired
            | ErrorKind::ConnectorMintFailed
            | ErrorKind::Web { .. }
            | ErrorKind::GrantRequired
            | ErrorKind::Memory { .. } => None,
        }
    }
    /// Current resource tag when a conditional task mutation lost its version.
    #[must_use]
    pub fn durable_task_precondition_tag(&self) -> Option<&str> {
        match &self.inner.kind {
            ErrorKind::DurableTaskPrecondition { current_etag } => Some(current_etag),
            ErrorKind::DurableTaskStorageSigning { .. }
            | ErrorKind::DurableTaskStorageSigningParameters { .. }
            | ErrorKind::DurableTaskStorageRequest { .. }
            | ErrorKind::DurableTaskStorage { .. }
            | ErrorKind::DurableTaskRemote { .. }
            | ErrorKind::DurableTaskRemoteStatus { .. }
            | ErrorKind::DurableTaskRemoteCooldown { .. }
            | ErrorKind::DecisionRequest { .. }
            | ErrorKind::DecisionDeadline { .. }
            | ErrorKind::DurableTaskReadTimeout { .. }
            | ErrorKind::DurableTaskStatementCancelled { .. }
            | ErrorKind::TurnWrite { .. }
            | ErrorKind::DurableTaskDocument { .. }
            | ErrorKind::DurableTaskState { .. }
            | ErrorKind::UsageCount { .. }
            | ErrorKind::DurableTaskCounter { .. }
            | ErrorKind::DurableTaskControlTurn { .. }
            | ErrorKind::DurableTaskControlConflict { .. }
            | ErrorKind::DurableTaskRefused { .. }
            | ErrorKind::FleetRefused { .. }
            | ErrorKind::SubagentRefused { .. }
            | ErrorKind::UploadRefused { .. }
            | ErrorKind::TurnCheckpointRefused { .. }
            | ErrorKind::TurnCheckpointFailure { .. }
            | ErrorKind::Context { .. }
            | ErrorKind::Triggers { .. }
            | ErrorKind::Cron { .. }
            | ErrorKind::Datastore { .. }
            | ErrorKind::Runner { .. }
            | ErrorKind::Approval { .. }
            | ErrorKind::Credential { .. }
            | ErrorKind::Billing { .. }
            | ErrorKind::Query { .. }
            | ErrorKind::RowMalformed { .. }
            | ErrorKind::Events { .. }
            | ErrorKind::Outbound { .. }
            | ErrorKind::Rejected { .. }
            | ErrorKind::Mint { .. }
            | ErrorKind::Entropy { .. }
            | ErrorKind::ConfigUnreadable { .. }
            | ErrorKind::FleetRowUnreadable
            | ErrorKind::VaultDataInvalid
            | ErrorKind::SequenceCorrupt
            | ErrorKind::PostureCorrupt
            | ErrorKind::StaleFence
            | ErrorKind::RunNotFound
            | ErrorKind::RunLost
            | ErrorKind::RunCancelled
            | ErrorKind::RenewalNoCredits
            | ErrorKind::MessageNoChannel
            | ErrorKind::Scrub { .. }
            | ErrorKind::IntegrationNotConnected
            | ErrorKind::MintUnconfigured
            | ErrorKind::GithubReconnectRequired
            | ErrorKind::GithubMintFailed
            | ErrorKind::ConnectorReconnectRequired
            | ErrorKind::ConnectorMintFailed
            | ErrorKind::Web { .. }
            | ErrorKind::GrantRequired
            | ErrorKind::Memory { .. } => None,
        }
    }
}
