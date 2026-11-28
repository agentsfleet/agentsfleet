//! What actually went wrong: the private kinds, with their typed causes.

/// Crate-visible so a raise site can name the variant.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    #[error("the datastore backing the fleet lifecycle would not answer")]
    Datastore {
        #[source]
        source: afd_db::Error,
    },

    #[error("statement failed during {context}")]
    Query {
        context: &'static str,
        #[source]
        source: sqlx::Error,
    },

    #[error("fleet.fleets.{column} holds {stored}, which this build does not know")]
    RowMalformed {
        column: &'static str,
        /// The stored bytes, so the log names what a newer daemon wrote.
        stored: Box<str>,
    },

    #[error("the fleet store holds unreadable JSON")]
    Stored {
        /// serde's position and expected type; never the private text it read.
        #[source]
        source: af_core::json::Unreadable,
    },

    #[error("no fleet with that id lives in this workspace")]
    NotFound,

    /// The purge found a schedule still on the fleet, so the scheduler may
    /// still hold its registration.
    ///
    /// Refused rather than cascaded: a registration whose row is gone keeps
    /// firing at a fleet nobody can find. The caller removes the fleet's
    /// schedules upstream first; a row here is one it could not remove, or
    /// one written since, and a repeated delete removes it.
    #[error("the fleet still holds a schedule the scheduler may have registered")]
    SchedulesRegistered,

    #[error("the caller is not a current member of the workspace")]
    Hidden,

    #[error("the fleet is archived, and archive is terminal")]
    Archived,

    #[error("the instance name already exists in this workspace")]
    NameExists,

    #[error("the fleet's resource version changed")]
    Stale { etag: String },

    #[error("the change omitted its version")]
    Precondition,

    #[error("the operation key belongs to another request")]
    Replay,

    #[error("the fleet the operation created was deleted")]
    Gone,

    #[error("the requested or selected model is unavailable")]
    Model,

    #[error("the selected model cannot receive an attached image")]
    ImageModel { model: String },

    #[error("the request is invalid")]
    Invalid { detail: &'static str },

    #[error("the request violates a declared bound")]
    Validation {
        #[source]
        source: garde::Report,
    },

    #[error("the fleet name is invalid")]
    Name {
        #[source]
        source: af_fleet_runtime::Error,
    },

    #[error("the first message could not be recorded")]
    TurnWrite {
        #[source]
        source: afd_turns::Error,
    },

    #[error("the fleet's grants could not be read")]
    Approval {
        #[source]
        source: afd_approval::Error,
    },

    #[error("the fleet's triggers could not be read or changed")]
    Triggers {
        #[source]
        source: afd_ingress::Error,
    },

    #[error("the workspace model could not be resolved")]
    Credential {
        #[source]
        source: afd_credential::Error,
    },

    #[error("an identifier could not be minted or read")]
    Identifier {
        #[source]
        source: af_core::error::Error,
    },

    #[error("entropy is unavailable")]
    Entropy {
        #[source]
        source: af_crypto::error::Error,
    },
}
