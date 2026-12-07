//! `[server]`: the listener, the request limits and the shutdown windows.

use garde::Validate;
use serde::Deserialize;

use super::seconds;

#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Server {
    #[garde(range(min = 1))]
    pub port: Option<u16>,
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub api_url: Option<String>,
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub app_url: Option<String>,
    #[garde(range(min = 1, max = 65_536))]
    pub max_in_flight_requests: Option<usize>,
    #[garde(range(min = 1, max = 65_536))]
    pub max_sse_streams: Option<usize>,
    /// On shutdown, how long open requests get to finish; longer than a
    /// runner answer already in flight may take.
    #[garde(range(min = DRAIN_SECONDS_MIN))]
    pub drain_timeout_seconds: u32,
    /// On shutdown, how long background tasks get to stop; longer than the
    /// telemetry flush, so the flush is joined rather than abandoned.
    #[garde(range(min = 2))]
    pub background_task_join_timeout_seconds: u32,
    /// Live-activity updates sent to dashboards at the same time.
    #[garde(range(min = 1))]
    pub max_live_activity_notices: usize,
    /// Largest request body a route reads; a larger one is refused 413.
    #[garde(range(min = 1))]
    pub max_request_body_mib: usize,
    /// How long a client gets to send a request's head, and then its body;
    /// past it the connection is dropped. A response is never timed.
    #[garde(range(min = 1))]
    pub read_timeout_seconds: u32,
    /// Largest HTTP request head buffer; a larger head is refused 431.
    #[garde(range(min = afd_api::MIN_REQUEST_HEADER_BYTES))]
    pub max_request_header_bytes: usize,
    /// `Retry-After` offset in seconds returned on 429 load-shed responses.
    #[garde(range(min = 1))]
    pub shed_retry_after_seconds: u32,
    /// Timeout for `/readyz` Postgres acquire and bus connectivity probes.
    #[garde(range(min = 1))]
    pub readyz_probe_timeout_seconds: u32,
    /// Heartbeat interval on idle dashboard SSE streams.
    #[garde(range(min = 1))]
    pub sse_keep_alive_seconds: u32,
    /// Initial backoff when an SSE stream resubscribes to the bus.
    #[garde(range(min = 1, max = self.sse_resubscribe_max_backoff_seconds.saturating_mul(1_000)))]
    pub sse_resubscribe_min_backoff_ms: u32,
    /// Maximum backoff when an SSE stream resubscribes to the bus.
    #[garde(range(min = 1))]
    pub sse_resubscribe_max_backoff_seconds: u32,
}

/// A runner answer in flight when the drain starts must finish inside it.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a five-second answer timeout is far below u32::MAX seconds"
)]
const DRAIN_SECONDS_MIN: u32 = af_core::timing::STREAM_ANSWER_TIMEOUT.as_secs() as u32 + 1;

impl Default for Server {
    fn default() -> Self {
        Self {
            port: None,
            api_url: None,
            app_url: None,
            max_in_flight_requests: None,
            max_sse_streams: None,
            drain_timeout_seconds: seconds(crate::serve::DRAIN_TIMEOUT),
            background_task_join_timeout_seconds: seconds(crate::supervisor::JOIN_TIMEOUT),
            max_live_activity_notices: afd_turns::view::activity::DEFAULT_ACTIVITY_NOTICES,
            max_request_body_mib: afd_http::body::DEFAULT_MAX_REQUEST_BODY_BYTES
                / afd_http::body::MIB,
            read_timeout_seconds: seconds(afd_api::DEFAULT_READ_TIMEOUT),
            max_request_header_bytes: afd_api::MAX_REQUEST_HEADER_BYTES,
            shed_retry_after_seconds: u32::try_from(afd_http::in_flight::RETRY_AFTER_SECONDS)
                .unwrap_or(1),
            readyz_probe_timeout_seconds: seconds(crate::probes::PROBE_TIMEOUT),
            sse_keep_alive_seconds: seconds(afd_sse::KEEP_ALIVE_INTERVAL),
            sse_resubscribe_min_backoff_ms: u32::try_from(
                afd_sse::RESUBSCRIBE_MIN_DELAY.as_millis(),
            )
            .unwrap_or(u32::MAX),
            sse_resubscribe_max_backoff_seconds: seconds(afd_sse::RESUBSCRIBE_MAX_DELAY),
        }
    }
}
