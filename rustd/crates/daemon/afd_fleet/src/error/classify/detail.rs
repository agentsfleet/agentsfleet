//! Safe caller-facing sentences for every native failure.

use af_core::error::{DETAIL_DATABASE_ERROR, DETAIL_DATABASE_UNAVAILABLE};

use super::super::{
    DETAIL_ACCESS_RESTRICTED, DETAIL_CONFIG_UNREADABLE, DETAIL_CONNECTOR_MINT_FAILED,
    DETAIL_CONNECTOR_RECONNECT, DETAIL_GITHUB_RECONNECT, DETAIL_INTEGRATION_NOT_CONNECTED,
    DETAIL_MESSAGE_NO_CHANNEL, DETAIL_MINT_FAILED, DETAIL_MINT_UNCONFIGURED,
    DETAIL_REGISTRATION_FAILED, DETAIL_RENEWAL_NO_CREDITS, DETAIL_RUN_LOST, DETAIL_RUN_NOT_FOUND,
    DETAIL_STALE_FENCE, DETAIL_VAULT_DATA_INVALID, Error, ErrorKind,
};

impl Error {
    /// The sentence the caller is told.
    ///
    /// A rejection quotes its own detail, because the caller can act on it —
    /// that is the whole reason the kind exists. Every other kind answers a
    /// FIXED sentence declared in `detail.rs`: an internal failure that quotes
    /// its cause is an internal failure leaking
    /// its cause to whoever provoked it, and the cause is in the log where an
    /// operator can read it beside the request id.
    ///
    /// Not an `Option`. Every refusal this plane writes carries a detail, and a
    /// `None` would push the choice of what to say into each handler — which is
    /// how two call sites end up describing one failure differently.
    #[must_use]
    pub fn detail(&self) -> &'static str {
        match self.inner.kind {
            ErrorKind::DurableTaskStorage { .. } | ErrorKind::DurableTaskStorageSigning { .. } | ErrorKind::DurableTaskStorageSigningParameters { .. } | ErrorKind::DurableTaskStorageRequest { .. } => crate::durable_task::DurableTaskRefusal::StorageUnavailable.detail(),
            ErrorKind::DurableTaskRemote { .. } | ErrorKind::DurableTaskRemoteStatus { .. } | ErrorKind::DurableTaskRemoteCooldown { .. } => crate::durable_task::DurableTaskRefusal::EffectUncertain.detail(),
            ErrorKind::DecisionRequest { .. } | ErrorKind::DecisionDeadline { .. } => crate::durable_task::DurableTaskRefusal::DecisionUnavailable.detail(),
            // The one kind whose sentence the CALL SITE chose: a rejection
            // names the field it refused. Every other kind's sentence is
            // decided here or by the crate it delegates to, so no handler can
            // describe one failure two ways.
            ErrorKind::Rejected { detail } => detail,
            ErrorKind::DurableTaskPrecondition { .. } => "the task resource version changed",
            ErrorKind::DurableTaskControlConflict { .. } => crate::durable_task::DurableTaskRefusal::StaleState.detail(),
            ErrorKind::DurableTaskRefused { reason } => reason.detail(),
            ErrorKind::FleetRefused { reason } => reason.detail(),
            ErrorKind::SubagentRefused { reason } => reason.detail(),
            ErrorKind::UploadRefused { reason, .. } => reason.detail(),
            ErrorKind::TurnCheckpointRefused { reason } | ErrorKind::TurnCheckpointFailure { reason, .. } => reason.detail(),
            ErrorKind::Memory { ref source } => source.detail(),
            ErrorKind::Runner { ref source } => source.detail(),
            ErrorKind::Triggers { ref source } => source.detail(),
            ErrorKind::Cron { ref source } => source.detail(),
            ErrorKind::TurnWrite { ref source } | ErrorKind::DurableTaskControlTurn { ref source, .. } => source.detail(),
            ErrorKind::Datastore { .. } | ErrorKind::DurableTaskReadTimeout { .. } | ErrorKind::DurableTaskStatementCancelled { .. } => DETAIL_DATABASE_UNAVAILABLE,
            // A corrupt sequence joins the two row faults: all three are the
            // database holding something this daemon cannot use, and a caller
            // is told the same thing because there is nothing it can do about
            // any of them.
            ErrorKind::Context { .. }
            | ErrorKind::UsageCount { .. }
            | ErrorKind::DurableTaskCounter { .. }
            | ErrorKind::DurableTaskState { .. }
            | ErrorKind::DurableTaskDocument { .. }
            | ErrorKind::Query { .. }
            | ErrorKind::RowMalformed { .. }
            | ErrorKind::Events { .. }
            // The delivery is a PostgreSQL row, so a ledger fault reads as a
            // database error and not a queue one. `afd_outbound::Error` can
            // also carry a QUEUE failure, but not on any path that reaches
            // here: this crate calls only `delivery::owe` and
            // `delivery::receipt`, and neither touches the stream.
            | ErrorKind::Outbound { .. }
            | ErrorKind::SequenceCorrupt
            | ErrorKind::PostureCorrupt => DETAIL_DATABASE_ERROR,
            ErrorKind::Billing { ref source } => source.detail(),
            ErrorKind::Credential { ref source } => source.detail(),
            ErrorKind::Approval { ref source } => source.detail(),
            ErrorKind::Mint { .. } | ErrorKind::Entropy { .. } => DETAIL_REGISTRATION_FAILED,
            ErrorKind::Scrub { .. } => af_core::error::DETAIL_OPERATION_FAILED,
            ErrorKind::VaultDataInvalid => DETAIL_VAULT_DATA_INVALID,
            ErrorKind::ConfigUnreadable { .. } => DETAIL_CONFIG_UNREADABLE,
            ErrorKind::FleetRowUnreadable => "The fleet's stored network setting cannot be read",
            ErrorKind::StaleFence => DETAIL_STALE_FENCE,
            ErrorKind::RunNotFound => DETAIL_RUN_NOT_FOUND,
            ErrorKind::RunLost => DETAIL_RUN_LOST,
            ErrorKind::RunCancelled => super::super::DETAIL_RUN_CANCELLED,
            ErrorKind::RenewalNoCredits => DETAIL_RENEWAL_NO_CREDITS,
            ErrorKind::MessageNoChannel => DETAIL_MESSAGE_NO_CHANNEL,
            ErrorKind::IntegrationNotConnected => DETAIL_INTEGRATION_NOT_CONNECTED,
            ErrorKind::MintUnconfigured => DETAIL_MINT_UNCONFIGURED,
            ErrorKind::GithubReconnectRequired => DETAIL_GITHUB_RECONNECT,
            ErrorKind::GithubMintFailed => DETAIL_MINT_FAILED,
            ErrorKind::ConnectorReconnectRequired => DETAIL_CONNECTOR_RECONNECT,
            ErrorKind::ConnectorMintFailed => DETAIL_CONNECTOR_MINT_FAILED,
            ErrorKind::Web { ref reason, .. } => reason.sentence(),
            ErrorKind::Notify { ref reason } => reason.sentence(),
            ErrorKind::AccessRestricted => DETAIL_ACCESS_RESTRICTED,
        }
    }
}
