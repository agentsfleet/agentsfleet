//! Problem descriptions for workspace remote MCP servers (`UZ-MCP-*`).

use super::Problem;
use crate::error_code;

/// This family's entries, in `REGISTRY` order.
pub(super) const MCP: &[Problem] = &[
    Problem {
        code: error_code::MCP_SERVER_NOT_FOUND,
        status: 404,
        title: "MCP server not found",
        hint: "No MCP server with that id exists in this workspace. List current servers with GET /v1/workspaces/{workspace_id}/mcp-servers.",
        user_message: Some(
            "We couldn't find that MCP server. It may have been removed — refresh the list.",
        ),
    },
    Problem {
        code: error_code::MCP_SLUG_TAKEN,
        status: 409,
        title: "MCP server slug already exists",
        hint: "Another MCP server in this workspace already uses this slug. Choose a different lowercase slug.",
        user_message: Some(
            "Another MCP server in this workspace already uses that slug. Choose a different one.",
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
        title: "MCP auth secret not found",
        hint: "The referenced `secret_name` does not exist in this workspace's vault. Create it under Secrets & ENVs first, then retry.",
        user_message: Some(
            "We couldn't find that auth secret in this workspace. Store it under Secrets & ENVs first, then try again.",
        ),
    },
    Problem {
        code: error_code::MCP_PROBE_FAILED,
        status: 502,
        title: "MCP server probe failed",
        hint: "The remote MCP server did not answer `initialize` and `tools/list` in time or rejected the credentials. Verify the URL and auth secret, then test again.",
        user_message: Some(
            "Couldn't connect to that MCP server. Check the URL and auth secret, then test again.",
        ),
    },
];
