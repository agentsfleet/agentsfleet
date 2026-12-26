//! Organization remote Model Context Protocol (MCP) server registry codes.

use super::ErrorCode;

/// No organization MCP server matches the requested identifier.
pub const MCP_SERVER_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-MCP-001");

/// Another MCP server in this organization already uses that slug.
pub const MCP_SLUG_TAKEN: ErrorCode = ErrorCode::declare("UZ-MCP-002");

/// The MCP server endpoint URL is not a valid public HTTPS origin.
pub const MCP_URL_INVALID: ErrorCode = ErrorCode::declare("UZ-MCP-003");

/// The MCP server requires an inline token or its stored token is missing.
pub const MCP_SECRET_NOT_FOUND: ErrorCode = ErrorCode::declare("UZ-MCP-004");

/// The remote MCP server did not complete `initialize` and `tools/list`.
pub const MCP_PROBE_FAILED: ErrorCode = ErrorCode::declare("UZ-MCP-005");
