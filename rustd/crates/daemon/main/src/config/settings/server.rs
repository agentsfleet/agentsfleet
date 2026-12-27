//! `[server]`: the listener, request limits, list page sizes, and read timeout.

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
    #[garde(range(min = 1))]
    pub max_in_flight_requests: Option<usize>,
    #[garde(range(min = 1))]
    pub max_sse_streams: Option<usize>,
    /// Rows a list returns when the caller names no size.
    #[garde(range(min = 1, max = self.max_page_size))]
    pub default_page_size: u32,
    /// Most rows any list returns at once.
    #[garde(range(min = 1))]
    pub max_page_size: u32,
    /// How long a client gets to send a request's head, and then its body;
    /// past it the connection is dropped. A response is never timed.
    #[garde(range(min = 1))]
    pub read_timeout_seconds: u32,
}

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
            read_timeout_seconds: seconds(afd_api::DEFAULT_READ_TIMEOUT),
        }
    }
}

impl From<&Server> for ApiTuning {
    fn from(server: &Server) -> Self {
        Self {
            default_page_size: server.default_page_size,
            max_page_size: server.max_page_size,
        }
    }
}
