//! Test-only [`RunVerbs`] implementation where every verb answers unreachable.

use super::{RunVerbs, ScheduleCall, Unanswered};

/// Verbs with nothing behind them: every call is unanswered.
///
/// For a run that runs with no control plane, in a suite, so a tool that
/// reaches for one says so rather than pretending it worked. Test-only, as
/// `af_egress::testing::closed` is: production always has a plane.
#[derive(Debug, Clone, Copy, Default)]
pub struct Closed;

/// The one [`Closed`] every caller borrows.
pub static CLOSED: Closed = Closed;

#[async_trait::async_trait]
impl RunVerbs for Closed {
    async fn schedules(&self, _call: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }

    async fn message(
        &self,
        _call_number: u64,
        _text: &str,
        _channel: Option<&str>,
    ) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }

    async fn notify(
        &self,
        _call_number: u64,
        _message: &str,
        _title: Option<&str>,
        _priority: af_wire::notify::NotifyPriority,
    ) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }
}
