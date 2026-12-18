//! Sends a push notification through the daemon under the run's fence.
//!
//! Each call mints one `item_id` and retries only on transport/daemon blips
//! carrying no specific notification error code, so a dropped 200 response
//! replays through `run::effect` without notifying twice.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::notify::{NotifyPriority, NotifyRequest, NotifyResponse};
use af_wire::paths::RUN_NOTIFICATIONS_SUFFIX;
use backon::Retryable as _;

use super::minted;
use crate::client::{ControlPlane, Verb, run_path};
use crate::error::Result;

impl ControlPlane {
    /// Sends one push notification for `run_id`, fenced by `fencing_token`.
    ///
    /// # Errors
    /// Returns a daemon problem (`UZ-CONN-010..014`, stale fence) or transport failure.
    pub(crate) async fn notify(
        &self,
        run_id: &Uuid7,
        fencing_token: u64,
        call_number: u64,
        message: &str,
        title: Option<&str>,
        priority: NotifyPriority,
    ) -> Result<NotifyResponse> {
        let item_id = minted()?;
        let path = run_path(run_id, RUN_NOTIFICATIONS_SUFFIX);
        let body = NotifyRequest {
            fencing_token,
            item_id: Cow::Borrowed(item_id.as_str()),
            call_number,
            message: Cow::Borrowed(message),
            title: title.map(Cow::Borrowed),
            priority,
        };
        let reply = (|| self.send_json(Verb::Notify, path.clone(), &body))
            .retry(
                self.runtime
                    .backoff()
                    .with_max_times(self.runtime.attempts() - 1),
            )
            .when(|error: &crate::Error| {
                error.is_retryable() && error.web_problem_code().is_none()
            })
            .await?;
        reply.decode()
    }
}
