//! Typed refusals returned by cross-turn async subagent verbs.

use std::fmt;

use af_core::error_code::{self, ErrorCode};

use crate::error::{Error, ErrorKind};

/// Why a subagent role definition, invocation, message, or termination was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentRefusal {
    /// Spawning would exceed `max_subagent_depth` (2).
    DepthCapReached,
    /// Spawning would exceed `max_concurrent_subagents` (8 per root lane).
    OpenCapReached,
    /// A custom role with that name is already defined on this conversation tree.
    RoleExists,
    /// Role or invocation requested tools or capabilities absent from the parent's policy.
    PrivilegeDenied,
    /// Invocation requested a model outside the parent's permitted model policy.
    ModelDenied,
    /// Invocation named a `type_name` that is neither built-in nor defined on this root lane.
    UnknownRole,
    /// Target subagent or recipient lane was not found in this conversation tree / workspace.
    LaneNotFound,
    /// Target or parent lane has already been cancelled.
    LaneCancelled,
}

impl SubagentRefusal {
    /// Registry error code mapped directly to its RFC 7807 status.
    #[must_use]
    pub const fn code(self) -> ErrorCode {
        match self {
            Self::DepthCapReached | Self::OpenCapReached => error_code::SUBAGENT_CAP_REACHED,
            Self::RoleExists => error_code::SUBAGENT_ROLE_EXISTS,
            Self::PrivilegeDenied | Self::ModelDenied => error_code::SUBAGENT_PRIVILEGE_DENIED,
            Self::UnknownRole => error_code::INVALID_REQUEST,
            Self::LaneNotFound => error_code::RUN_NOT_FOUND,
            Self::LaneCancelled => error_code::RUN_CANCELLED,
        }
    }

    /// Safe caller-facing detail sentence naming the exact recovery command where helpful.
    #[must_use]
    pub const fn detail(self) -> &'static str {
        match self {
            Self::DepthCapReached => {
                "Maximum subagent nesting depth (2) reached; complete work locally or call manage_subagents(action: \"list\")"
            }
            Self::OpenCapReached => {
                "Maximum concurrent open subagents (8) reached; call manage_subagents(action: \"list\") or wait for a child to settle"
            }
            Self::RoleExists => {
                "A subagent role with that name is already defined on this conversation"
            }
            Self::PrivilegeDenied => {
                "Subagent cannot receive write, MCP, or nested subagent capabilities absent from its parent's policy"
            }
            Self::ModelDenied => {
                "Requested subagent model override is outside the parent's permitted model policy"
            }
            Self::UnknownRole => {
                "Unknown subagent type_name; use research, coder, verifier, or define a custom role first with define_subagent"
            }
            Self::LaneNotFound => {
                "No subagent or conversation lane matches that identifier in this conversation tree; call manage_subagents(action: \"list\")"
            }
            Self::LaneCancelled => "Target lane has already been cancelled",
        }
    }
}

impl fmt::Display for SubagentRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.detail())
    }
}

impl From<SubagentRefusal> for Error {
    fn from(reason: SubagentRefusal) -> Self {
        Self::from(ErrorKind::SubagentRefused { reason })
    }
}
