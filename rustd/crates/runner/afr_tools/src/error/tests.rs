use std::time::Duration;

use super::{invalid_repository, mcp_connect_timeout, shared_directory, unhosted};

/// Only a refused run names a tool; the other failures name none, so their
/// log line carries no tool field.
#[test]
fn only_an_unhosted_tool_is_named() {
    assert_eq!(unhosted("shell").unhosted_tool(), Some("shell"));
    assert_eq!(invalid_repository("acme").unhosted_tool(), None);
    assert_eq!(shared_directory("a", "b").unhosted_tool(), None);
    let timeout = mcp_connect_timeout("slow", Duration::from_secs(1));
    assert_eq!(timeout.unhosted_tool(), None);
    assert_eq!(
        timeout.code(),
        af_core::error_code::INTERNAL_OPERATION_FAILED
    );
    assert_eq!(timeout.mcp_error_class(), "connect_timeout");
    assert_eq!(timeout.mcp_http_status(), None);
    assert_eq!(unhosted("shell").mcp_error_class(), "config");
    assert_eq!(unhosted("shell").mcp_http_status(), None);

    let refused = super::Error::from(guffbolt::tools::mcp::McpError::from(
        guffbolt::tools::outbound::Refused::new(guffbolt::tools::code::EGRESS_DENIED, "blocked"),
    ));
    assert_eq!(refused.mcp_error_class(), "egress_refused");
    assert_eq!(refused.mcp_http_status(), None);
}
