//! Problem descriptions for organization remote MCP servers (`UZ-MCP-*`).

use super::Problem;
use crate::error_code;

/// This family's entries, in `REGISTRY` order.
pub(super) const MCP: &[Problem] = &[
    Problem {
        code: error_code::MCP_SERVER_NOT_FOUND,
        status: 404,
        title: "MCP server not found",
        hint: "No MCP server with that id exists in this organization. List current servers with GET /v1/tenants/me/mcp-servers.",
        user_message: Some(
            "We couldn't find that MCP server. It may have been removed — refresh the list.",
        ),
    },
    Problem {
        code: error_code::MCP_SLUG_TAKEN,
        status: 409,
        title: "MCP server slug already exists",
        hint: "Another MCP server in this organization already uses this slug. Choose a different lowercase slug.",
        user_message: Some(
            "Another MCP server in this organization already uses that slug. Choose a different one.",
        ),
    },
    Problem {
        code: error_code::MCP_URL_INVALID,
        status: 400,
        title: "MCP server endpoint URL invalid or unsafe",
        hint: "`endpoint_url` must be an `https://` URL targeting a public host (no loopback, private, link-local, or cloud-metadata address, and no embedded credentials).",
        user_message: Some(
            "That MCP server URL isn't allowed. Use a public https:// URL with no private address, at most 1,048,576 characters long.",
        ),
    },
    Problem {
        code: error_code::MCP_SECRET_NOT_FOUND,
        status: 400,
        title: "MCP authentication token required",
        hint: "Provide a token or API key when enabling authentication or changing the server endpoint, authentication method, or header name.",
        user_message: Some("Enter a token or API key for this MCP server, then try again."),
    },
    Problem {
        code: error_code::MCP_PROBE_FAILED,
        status: 502,
        title: "MCP server probe failed",
        hint: "The remote MCP server did not answer `initialize` and `tools/list` in time or rejected the credentials. Verify the URL and token, then test again.",
        user_message: Some(
            "Couldn't connect to that MCP server. Check the URL and token, then test again.",
        ),
    },
];
