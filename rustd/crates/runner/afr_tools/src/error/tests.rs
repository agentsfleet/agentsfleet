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

/// The log of a server skipped for two tools of one name says which two; no
/// other failure names any.
#[test]
fn a_shared_tool_name_names_both_tools() {
    let shared = crate::Error::from(guffbolt::tools::mcp::McpError::SharedName {
        name: "mcp__docs__get_user".to_owned(),
        first: "get.user".to_owned(),
        second: "get_user".to_owned(),
    });

    assert_eq!(shared.mcp_error_class(), "shared_name");
    assert_eq!(shared.mcp_shared_tools(), Some(("get.user", "get_user")));
    assert_eq!(unhosted("shell").mcp_shared_tools(), None);
}
