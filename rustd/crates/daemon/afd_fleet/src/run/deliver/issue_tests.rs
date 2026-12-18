//! Unit tests for `issue` assignment preparation.

use super::withhold_task_tools;
use crate::policy::catalog::{TASK_TOOLS, offered};

#[test]
fn a_run_without_a_decision_profile_is_offered_no_task_tools() {
    let count = |tools: &[std::borrow::Cow<'_, str>]| {
        tools
            .iter()
            .filter(|t| TASK_TOOLS.contains(&t.as_ref()))
            .count()
    };
    let (mut incapable, mut unprofiled, mut judged) =
        (offered(false), offered(true), offered(true));
    withhold_task_tools(&mut incapable, false);
    withhold_task_tools(&mut unprofiled, false);
    withhold_task_tools(&mut judged, true);
    assert_eq!(count(&incapable), 0);
    assert_eq!(count(&unprofiled), 0);
    assert_eq!(count(&judged), TASK_TOOLS.len());
    assert_eq!(unprofiled.len(), incapable.len(), "only the task tools go");
}
