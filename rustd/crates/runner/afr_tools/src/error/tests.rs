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
}
