//! `[server]`: the listener, request limits, list page sizes, and shutdown windows.

use garde::Validate;
use serde::Deserialize;

use super::seconds;
use crate::config::tuning::ApiTuning;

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
    /// Rows a list returns when the caller names no size.
    #[garde(range(min = 1, max = self.max_page_size))]
    pub default_page_size: u32,
    /// Most rows any list returns at once.
    #[garde(range(min = 1))]
    pub max_page_size: u32,
    /// Messages a fleet's chat returns when the caller names no size.
    #[garde(range(min = 1, max = self.max_thread_page_size))]
    pub default_thread_page_size: u32,
    /// Most messages a fleet's chat returns at once.
    #[garde(range(min = 1))]
    pub max_thread_page_size: u32,
    /// On shutdown, how long open requests get to finish; longer than a
    /// runner answer already in flight may take.
    #[garde(range(min = DRAIN_SECONDS_MIN))]
    pub drain_timeout_seconds: u32,
    /// On shutdown, how long background tasks get to stop; longer than the
    /// telemetry flush, so the flush is joined rather than abandoned.
    #[garde(range(min = JOIN_SECONDS_MIN))]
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
}

/// A runner answer in flight when the drain starts must finish inside it.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a five-second answer timeout is far below u32::MAX seconds"
)]
const DRAIN_SECONDS_MIN: u32 = af_core::timing::STREAM_ANSWER_TIMEOUT.as_secs() as u32 + 1;

/// The shutdown flush must finish inside the join.
#[expect(
    clippy::cast_possible_truncation,
    reason = "an eight-second flush budget is far below u32::MAX seconds"
)]
const JOIN_SECONDS_MIN: u32 = crate::serve::FLUSH_BUDGET.as_secs() as u32 + 1;

impl Default for Server {
    fn default() -> Self {
        let pages = ApiTuning::default();
        Self {
            port: None,
            api_url: None,
            app_url: None,
            max_in_flight_requests: None,
            max_sse_streams: None,
            default_page_size: pages.default_page_size,
            max_page_size: pages.max_page_size,
            default_thread_page_size: pages.default_thread_page_size,
            max_thread_page_size: pages.max_thread_page_size,
            drain_timeout_seconds: seconds(crate::serve::DRAIN_TIMEOUT),
            background_task_join_timeout_seconds: seconds(crate::supervisor::JOIN_TIMEOUT),
            max_live_activity_notices: afd_turns::view::activity::DEFAULT_ACTIVITY_NOTICES,
            max_request_body_mib: afd_http::body::DEFAULT_MAX_REQUEST_BODY_BYTES
                / afd_http::body::MIB,
            read_timeout_seconds: seconds(afd_api::DEFAULT_READ_TIMEOUT),
        }
    }
}

impl From<&Server> for ApiTuning {
    fn from(server: &Server) -> Self {
        Self {
            default_page_size: server.default_page_size,
            max_page_size: server.max_page_size,
            default_thread_page_size: server.default_thread_page_size,
            max_thread_page_size: server.max_thread_page_size,
        }
    }
}
