//! The supervisor's bounds the runner's file chooses: its calls to the
//! daemon, the live tail, decision calls, what every sandbox enforces and how
//! long a resumed park has to answer.
//!
//! Every default is the constant the supervisor ran with before the file
//! could choose it. The binary checks the file; this crate takes the values.

use std::time::Duration;

use af_providers::decision::DecisionTimeouts;
use afr_engine::Limits;

use crate::activity::{FLUSH_EVERY, MAX_BATCH_BYTES, MAX_BATCHES_HELD};
use crate::client::CALL_TIMEOUT;
use crate::downlink::reconnect::HTTP3_SKIP;

/// The shortest a chosen call timeout may be, in seconds.
///
/// A call timeout must outlast the daemon's message deadline: shorter, a
/// slow channel reads as a daemon that never answered, and the model posts
/// its line again.
pub const CALL_TIMEOUT_MIN_SECONDS: u64 =
    af_wire::message_verb::MESSAGE_DELIVERY_DEADLINE.as_secs() + 1;

/// How long a resumed parked sandbox's guest agent has to answer before the
/// park is given up for a fresh sandbox, by default.
///
/// Two seconds is Indy's number (Indy, Nov 27, 2026: "park resume wait 2 s"). The runner's
/// `[sandbox] park_resume_timeout_seconds` chooses it.
pub const PARK_RESUME_TIMEOUT: Duration = Duration::from_secs(2);

/// Default free-worker reserve kept unconsumed by parked sandboxes.
pub const PARK_FREE_WORKER_RESERVE: usize = 1;

/// Default maximum attempts for a durable-task decision call (1 retry).
pub const DECISION_MAX_ATTEMPTS: usize = 2;

/// Default fallback retry backoff when a decision 429/529 omits `Retry-After`.
pub const DECISION_RETRY_BACKOFF: Duration = Duration::from_millis(250);

/// Default browser readiness, navigation, and reap timeout.
pub const BROWSER_TIMEOUT: Duration = af_guest_wire::timing::CALL_DEADLINE;

/// Default maximum accessibility snapshot byte budget.
pub const BROWSER_SNAPSHOT_MAX_BYTES: usize = 40_000;

/// Checkpoint capture and restore transfer bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryTuning {
    /// Per-object presigned PUT/GET request timeout.
    pub transfer_timeout: Duration,
    /// Per-object presigned PUT/GET TCP/TLS connect timeout.
    pub transfer_connect_timeout: Duration,
    /// Concurrent presigned object PUT fan-out during checkpoint capture.
    pub upload_concurrency: usize,
    /// Sealed upload batch memory ceiling in bytes.
    pub upload_batch_bytes: u64,
    /// Concurrent presigned object GET fan-out and restore window size.
    pub download_concurrency: usize,
    /// Remaining pin TTL triggering proactive renewal during capture/restore.
    pub pin_renew_lead: Duration,
}

impl RecoveryTuning {
    /// Maximum stored ciphertext bytes for one full 8 MiB checkpoint chunk.
    pub const MAX_OBJECT_BYTES: u64 = af_chunk_store::MAX_OBJECT_BYTES;

    /// Compiled defaults before runner TOML overrides.
    pub const DEFAULT: Self = Self {
        transfer_timeout: Duration::from_secs(60),
        transfer_connect_timeout: Duration::from_secs(5),
        upload_concurrency: 4,
        upload_batch_bytes: 4 * af_chunk_store::MAX_OBJECT_BYTES,
        download_concurrency: af_chunk_store::READ_WINDOW,
        pin_renew_lead: Duration::from_secs(90),
    };
}

// At the minimum supported runner timeout the daemon can still name its outcome.
const _: () = assert!(af_wire::web::WEB_DEADLINE.as_secs() < CALL_TIMEOUT_MIN_SECONDS);

/// The supervisor's chosen bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuning {
    /// How long one call to the daemon may take, end to end.
    pub call_timeout: Duration,
    /// Live-tail batches queued or in flight at once; at least two, one in
    /// flight and one queued.
    pub activity_batches_held: usize,
    /// The most frame bytes one live-tail batch carries.
    pub activity_batch_bytes: usize,
    /// How long a partial live-tail batch waits before flushing.
    pub activity_flush_interval: Duration,
    /// How long a settled run waits for its live tail to finish draining.
    pub activity_drain_timeout: Duration,
    /// How long HTTP/3 is skipped after failing while HTTP/2 connects.
    pub http3_skip: Duration,
    /// Duplex control and data frame buffer pools for the runner stream.
    pub frame_memory: af_stream::MemoryLimits,
    /// Optional UDP receive payload ceiling advertised over QUIC.
    pub max_udp_payload_bytes: Option<usize>,
    /// How long a decision call may take to connect, and to finish.
    pub decision: DecisionTimeouts,
    /// Maximum attempts for a durable-task decision call (1 initial + retries).
    pub decision_max_attempts: usize,
    /// Default fallback backoff after a decision 429/529 without `Retry-After`.
    pub decision_retry_backoff: Duration,
    /// What every run's sandbox enforces.
    pub limits: Limits,
    /// How long a resumed parked sandbox's guest agent has to answer.
    pub park_resume_timeout: Duration,
    /// How long an answered turn waits for a parallel sandbox build to finish.
    pub build_after_answer_timeout: Duration,
    /// Free worker slots preserved ahead of parked sandboxes.
    pub park_free_worker_reserve: usize,
    /// Browser readiness, navigation, and reap deadline.
    pub browser_timeout: Duration,
    /// Accessibility snapshot truncation ceiling in bytes.
    pub browser_snapshot_max_bytes: usize,
    /// Pre-expiry credential refresh lead for supervisor-side egress guards.
    pub egress_credential_refresh_margin: Duration,
    /// Checkpoint capture and restore transfer tuning.
    pub recovery: RecoveryTuning,
}

impl Tuning {
    /// The bounds the supervisor held before the file could choose them.
    pub const DEFAULT: Self = Self {
        call_timeout: CALL_TIMEOUT,
        activity_batches_held: MAX_BATCHES_HELD,
        activity_batch_bytes: MAX_BATCH_BYTES,
        activity_flush_interval: FLUSH_EVERY,
        activity_drain_timeout: crate::run_loop::ACTIVITY_DRAIN_WAIT,
        http3_skip: HTTP3_SKIP,
        frame_memory: af_stream::MemoryLimits::DEFAULT,
        max_udp_payload_bytes: None,
        decision: DecisionTimeouts::DEFAULT,
        decision_max_attempts: DECISION_MAX_ATTEMPTS,
        decision_retry_backoff: DECISION_RETRY_BACKOFF,
        limits: Limits::DEFAULT,
        park_resume_timeout: PARK_RESUME_TIMEOUT,
        build_after_answer_timeout: Duration::from_secs(20),
        park_free_worker_reserve: PARK_FREE_WORKER_RESERVE,
        browser_timeout: BROWSER_TIMEOUT,
        browser_snapshot_max_bytes: BROWSER_SNAPSHOT_MAX_BYTES,
        egress_credential_refresh_margin: af_egress::CREDENTIAL_REFRESH_MARGIN,
        recovery: RecoveryTuning::DEFAULT,
    };
}
