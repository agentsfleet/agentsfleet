//! How a run that cannot go on ends: the failure logged under its registry
//! code, and the ending its report carries.

use af_core::error_code::{Coded, Logged};
use af_wire::report::FailureClass;
use afr_agent::Unhosted;

use super::{
    DETAIL_CONFIGURATION, DETAIL_UNHOSTED, DETAIL_UNHOSTED_PROVIDER, DETAIL_UNSUPPORTED_EFFORT,
    EVENT_EFFORT_REFUSED, EVENT_UNHOSTED, EVENT_UNHOSTED_PROVIDER, Run,
};
use crate::report::Ending;

impl Run<'_> {
    /// Logs why the engine refused admission before preparing the run.
    pub(super) fn unhosted(&self, refusal: &afr_agent::Error) -> Ending {
        let (event, detail, name) = match refusal.unhosted() {
            Some(Unhosted::Provider(name)) => (
                EVENT_UNHOSTED_PROVIDER,
                DETAIL_UNHOSTED_PROVIDER,
                Some(name),
            ),
            Some(Unhosted::Tool(name)) => (EVENT_UNHOSTED, DETAIL_UNHOSTED, Some(name)),
            Some(Unhosted::ReasoningEffort) => {
                (EVENT_EFFORT_REFUSED, DETAIL_UNSUPPORTED_EFFORT, None)
            }
            None => (EVENT_UNHOSTED, DETAIL_CONFIGURATION, None),
        };
        let code = refusal.code().as_str();
        let run_id = self.ids.run.as_str();
        tracing::error!(error_code = code, run_id, name, event);
        failed(FailureClass::StartupPosture, detail)
    }

    /// Logs why a run could not start, and ends it at startup.
    pub(super) fn refuse(
        &self,
        failure: &impl Coded,
        event: &'static str,
        detail: &'static str,
    ) -> Ending {
        self.fail(failure, FailureClass::StartupPosture, event, detail)
    }

    /// Logs a failure from any crate the run runs through, and ends the
    /// run as `class`.
    pub(super) fn fail(
        &self,
        failure: &impl Coded,
        class: FailureClass,
        event: &'static str,
        detail: &'static str,
    ) -> Ending {
        let Logged { error_code, reason } = failure.logged();
        let run_id = self.ids.run.as_str();
        tracing::warn!(error_code, run_id, reason, event, detail);
        failed(class, detail)
    }
}

/// An ending that never ran the turn to its end.
pub(super) const fn failed(class: FailureClass, detail: &'static str) -> Ending {
    Ending::Failed { class, detail }
}
