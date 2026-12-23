//! Private causal failures; the parent generates the one public error shell.

#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    #[error("{reason}")]
    Web {
        reason: crate::run::web::Failure,
        #[source]
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    },
    #[error("{reason}")]
    Notify { reason: crate::run::notify::Failure },
    #[error("a saved usage count cannot be represented as a nonnegative metric")]
    UsageCount {
        #[source]
        source: std::num::TryFromIntError,
    },

    #[error("private checkpoint upload authorization could not be signed")]
    DurableTaskStorageSigning {
        #[source]
        source: aws_sigv4::http_request::SigningError,
    },
    #[error("private checkpoint upload signing parameters are unavailable")]
    DurableTaskStorageSigningParameters {
        #[source]
        source: aws_sigv4::sign::v4::signing_params::BuildError,
    },
    #[error("private checkpoint upload request could not be constructed")]
    DurableTaskStorageRequest {
        #[source]
        source: http::Error,
    },

    #[error("private checkpoint storage could not establish object custody")]
    DurableTaskStorage {
        #[source]
        source: object_store::Error,
    },
    #[error("the native GitHub request did not produce a confirmed receipt")]
    DurableTaskRemote {
        #[source]
        source: reqwest::Error,
    },
    #[error("the native GitHub request returned status {status}")]
    DurableTaskRemoteStatus { status: u16 },
    #[error("GitHub requested a cooldown after status {status}")]
    DurableTaskRemoteCooldown { status: u16, until: jiff::Timestamp },
    #[error("the complete decision request cannot be represented within its reviewed bounds")]
    DecisionRequest {
        #[source]
        source: garde::Report,
    },
    #[error("the native decision operation exceeded its deadline")]
    DecisionDeadline {
        #[source]
        source: tokio::time::error::Elapsed,
    },
    #[error("task progress could not be read before its deadline")]
    DurableTaskReadTimeout {
        #[source]
        source: tokio::time::error::Elapsed,
    },
    #[error("the database cancelled an overdue task progress read")]
    DurableTaskStatementCancelled {
        #[source]
        source: sqlx::Error,
    },
    #[error("task continuation turn write failed")]
    TurnWrite {
        #[source]
        source: afd_turns::Error,
    },
    #[error("the task timer store could not update timers")]
    Cron {
        #[source]
        source: afd_cron::Error,
    },
    #[error("a stored task document is malformed")]
    DurableTaskDocument {
        #[source]
        source: af_core::json::Unreadable,
    },
    #[error("a stored task lifecycle state is unknown")]
    DurableTaskState {
        #[source]
        source: serde::de::value::Error,
    },
    #[error("task counter {column} cannot be represented")]
    DurableTaskCounter {
        column: &'static str,
        #[source]
        source: std::num::TryFromIntError,
    },
    #[error("the task continuation could not be admitted")]
    DurableTaskControlTurn {
        state: af_wire::durable_task::DurableTaskState,
        #[source]
        source: afd_turns::Error,
    },
    #[error("the task generation or lifecycle state changed")]
    DurableTaskControlConflict {
        state: af_wire::durable_task::DurableTaskState,
    },
    #[error("the task resource version changed")]
    DurableTaskPrecondition { current_etag: String },
    #[error("{reason}")]
    DurableTaskRefused {
        reason: crate::durable_task::DurableTaskRefusal,
    },
    #[error("{reason}")]
    FleetRefused {
        reason: crate::run::refusal::FleetRefusal,
    },
    #[error("{reason}")]
    SubagentRefused {
        reason: crate::subagent::SubagentRefusal,
    },
    #[error("{reason}")]
    UploadRefused {
        reason: crate::upload::UploadRefusal,
        #[source]
        source: Option<Box<dyn std::error::Error + Send + Sync>>,
    },
    #[error("{reason}")]
    TurnCheckpointRefused {
        reason: crate::run::turn_checkpoint::TurnCheckpointRefusal,
    },
    #[error("a turn checkpoint is invalid during {context}")]
    TurnCheckpointFailure {
        reason: crate::run::turn_checkpoint::TurnCheckpointRefusal,
        context: &'static str,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error("the private working context could not be accessed")]
    Context {
        #[source]
        source: af_context::Error,
    },
    #[error("the fleet's trigger rows could not be read or written")]
    Triggers {
        #[source]
        source: afd_ingress::Error,
    },
    #[error("the datastore backing the runner plane would not answer")]
    Datastore {
        #[source]
        source: afd_db::Error,
    },

    #[error("the runner host could not establish run capacity")]
    Runner {
        #[source]
        source: afd_runner::Error,
    },

    #[error("the access restriction store could not answer for the runner plane")]
    Approval {
        #[source]
        source: afd_approval::Error,
    },

    #[error("the credential plane could not answer for the runner plane")]
    Credential {
        #[source]
        source: afd_credential::Error,
    },

    #[error("the billing store could not answer for the runner plane")]
    Billing {
        #[source]
        source: afd_billing::Error,
    },

    #[error("statement failed during {context}")]
    Query {
        context: &'static str,
        #[source]
        source: sqlx::Error,
    },

    #[error("a {table} row holds a value this daemon cannot read: {column}")]
    RowMalformed {
        table: &'static str,
        column: &'static str,
        #[source]
        source: af_core::error::Error,
    },

    #[error("the event store could not answer for the runner plane")]
    Events {
        #[source]
        source: afd_turns::view::Error,
    },

    /// The delivery ledger would not answer.
    ///
    /// `afd_outbound` owns `loops.done_connector_turns`, and the report path commits
    /// an delivery through it inside its own transaction — so a failure there
    /// is a failure of THIS transaction and has to reach the caller as one.
    /// Distinct from [`Self::Datastore`] because the delivery is a PostgreSQL
    /// row, not a queue entry, and the two fail for different reasons.
    #[error("the delivery ledger could not answer for the runner plane")]
    Outbound {
        #[source]
        source: afd_outbound::Error,
    },

    #[error("{detail}")]
    Rejected { detail: &'static str },

    #[error("an identifier could not be minted from the current instant")]
    Mint {
        #[from]
        source: af_core::error::Error,
    },

    #[error("could not draw the entropy a credential is minted from")]
    Entropy {
        #[source]
        source: af_crypto::error::Error,
    },

    #[error("the fleet's stored configuration cannot be read")]
    ConfigUnreadable {
        #[from]
        source: af_fleet_runtime::Error,
    },

    #[error("the fleet's stored network scope cannot be read")]
    FleetRowUnreadable,

    #[error("a stored credential body is not the JSON object the tool bridge addresses")]
    VaultDataInvalid,

    #[error("a stored native sequence is outside its permitted range")]
    SequenceCorrupt,

    #[error("a stored posture is none this daemon prices under")]
    PostureCorrupt,

    #[error("the reporting holder's fence is behind the fleet's live sequence")]
    StaleFence,

    #[error("no run with that id belongs to the presenting runner")]
    RunNotFound,

    #[error("the run is no longer this runner's to renew")]
    RunLost,

    #[error("the fleet was archived and this run must stop")]
    RunCancelled,

    #[error("the tenant's credit pool cannot fund another slice of this run")]
    RenewalNoCredits,

    #[error("the held event recorded no thread a message can go to")]
    MessageNoChannel,

    #[error("the fleet's secret values could not be gathered into a mask")]
    Scrub {
        #[source]
        source: af_secrets::Error,
    },

    #[error("this workspace has connected no integration under that name")]
    IntegrationNotConnected,

    #[error("this deployment holds no platform credential for that connector")]
    MintUnconfigured,

    #[error("the GitHub App installation this handle names is gone")]
    GithubReconnectRequired,

    #[error("GitHub returned no installation token this daemon would hand over")]
    GithubMintFailed,

    #[error("the connector's stored authorization is no longer redeemable")]
    ConnectorReconnectRequired,

    #[error("the connector's token exchange produced no credential")]
    ConnectorMintFailed,

    #[error("access to that resource is restricted on this fleet")]
    AccessRestricted,

    #[error("the fleet's memory could not be read or written")]
    Memory {
        #[source]
        source: afd_memory::Error,
    },
}
