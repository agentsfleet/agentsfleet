//! Non-report commands use ordinary tagged decoding; raw report data stays borrowed separately.

use super::{ActivityRequest, FoldRequest, HeartbeatRequest, ParkedFleets, Up};
use serde::Deserialize;
use std::{borrow::Cow, num::NonZeroU64};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Other<'a> {
    Hello {
        request_id: NonZeroU64,
        #[serde(default, borrow, skip_serializing_if = "Option::is_none")]
        connection_id: Option<Cow<'a, str>>,
        #[serde(borrow)]
        running: Vec<Cow<'a, str>>,
        credits: usize,
        #[serde(default, borrow, skip_serializing_if = "Option::is_none")]
        unconfirmed_connection_id: Option<Cow<'a, str>>,
    },
    Confirm {
        request_id: NonZeroU64,
        #[serde(borrow)]
        connection_id: Cow<'a, str>,
    },
    Ready {
        credits: usize,
        revision: NonZeroU64,
        observed_assignments: u64,
    },
    LeaseHeartbeat {
        request_id: NonZeroU64,
        #[serde(borrow)]
        connection_id: Cow<'a, str>,
        #[serde(borrow)]
        host_facts: HeartbeatRequest<'a>,
        #[serde(default, borrow)]
        active_attempts: Vec<Cow<'a, str>>,
        #[serde(default, borrow)]
        parked: ParkedFleets<'a>,
        #[serde(default)]
        closing: bool,
    },
    Ping {
        request_id: NonZeroU64,
    },
    UsageReport {
        request_id: NonZeroU64,
        #[serde(borrow)]
        attempt_id: Cow<'a, str>,
        fencing_token: u64,
        seq: u32,
        lines: crate::usage::RequestLines,
    },
    Progress {
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        #[serde(borrow)]
        request: ActivityRequest<'a>,
    },
    Folds {
        request_id: NonZeroU64,
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        request: FoldRequest,
    },
    TurnCheckpoint {
        request_id: NonZeroU64,
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        request: Cow<'a, crate::run::TurnCheckpointCommand>,
    },
    ContextLoad {
        request_id: NonZeroU64,
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        request: crate::context::ContextLoadRequest,
    },
    ContextSave {
        request_id: NonZeroU64,
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        request: Cow<'a, crate::context::ContextSaveRequest>,
    },
}

// Both enums carry the same fields; forwarding stays exhaustive as variants change.
macro_rules! forward {
    ($value:expr, $($variant:ident { $($field:ident),* }),+ $(,)?) => {
        match $value { $(Other::$variant { $($field),* } => Self::$variant { $($field),* }),+ }
    };
}

impl<'a> From<Other<'a>> for Up<'a> {
    fn from(value: Other<'a>) -> Self {
        forward!(
            value,
            Hello {
                request_id,
                connection_id,
                running,
                credits,
                unconfirmed_connection_id
            },
            Confirm {
                request_id,
                connection_id
            },
            Ready {
                credits,
                revision,
                observed_assignments
            },
            LeaseHeartbeat {
                request_id,
                connection_id,
                host_facts,
                active_attempts,
                parked,
                closing
            },
            Ping { request_id },
            UsageReport {
                request_id,
                attempt_id,
                fencing_token,
                seq,
                lines
            },
            Progress { run_id, request },
            Folds {
                request_id,
                run_id,
                request
            },
            TurnCheckpoint {
                request_id,
                run_id,
                request
            },
            ContextLoad {
                request_id,
                run_id,
                request
            },
            ContextSave {
                request_id,
                run_id,
                request
            },
        )
    }
}
