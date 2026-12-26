//! Organization-scoped remote HTTPS Model Context Protocol (MCP) servers.

pub mod hosted;
pub mod model;
pub mod probe;
pub mod record;
mod refresh;
mod row;
pub mod store;
mod store_probe;
mod store_write;

pub use self::model::{
    AuthKind, EnabledMcpServer, MAX_AUTH_HEADER_LEN, MAX_DISPLAY_NAME_LEN, MAX_ENDPOINT_URL_LEN,
    MAX_SLUG_LEN, McpEndpointUrl, McpServerPatch, McpServerRecord, McpSlug, NewMcpServer,
    ProbeOutcome, ProbedTool, extract_secret_token, validate_auth_header, validate_create_auth,
    validate_display_name, validate_inline_token,
};
pub use self::probe::{DEFAULT_PROBE_TIMEOUT, HttpMcpProbe, McpProbe, ProbeTarget};
pub use self::store::McpServers;

/// The production claim statement, for a test that claims as another worker.
#[cfg(feature = "test-util")]
pub const CLAIM_HOSTED_REFRESH: &str = refresh::CLAIM_HOSTED_REFRESH;

/// The production release statement, for the stale-owner regression test.
#[cfg(feature = "test-util")]
pub const RELEASE_HOSTED_REFRESH: &str = refresh::RELEASE_HOSTED_REFRESH;
