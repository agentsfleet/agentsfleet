//! The run's fenced daemon verbs as `guffbolt`'s notification backend.
//!
//! Only the masked message, optional title, and priority leave the runner;
//! the daemon holds every notification credential.

use af_wire::notify::NotifyPriority;
use guffbolt::CallRef;
use guffbolt::tools::notify::{Notification, Notifier, NotifyFuture, Priority};

use crate::verbs::Fenced;

const SENT: &str = "Notification sent.";

const fn wire_priority(priority: Priority) -> NotifyPriority {
    match priority {
        Priority::Low => NotifyPriority::Low,
        Priority::Normal => NotifyPriority::Normal,
        Priority::High => NotifyPriority::High,
    }
}

impl Notifier for Fenced<'_, '_> {
    fn notify<'a>(&'a self, call: &'a CallRef, note: Notification<'a>) -> NotifyFuture<'a> {
        Box::pin(async move {
            let priority = wire_priority(note.priority);
            let _delivered = self
                .send_notification(call, note.message, note.title, priority)
                .await?;
            Ok(SENT.to_owned())
        })
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "test module: an unmet precondition should fail the test loudly"
    )]

    use std::sync::Mutex;

    use af_egress::fixture::GRAFANA_TOKEN;
    use af_wire::notify::NotifyPriority;
    use serde_json::json;

    use crate::backed::Backends;
    use crate::testing::{RunFixture, call, no_sandbox};
    use crate::verbs::{RunVerbs, ScheduleCall, Unanswered};

    type RecordedCall = (u64, String, Option<String>, NotifyPriority);

    #[derive(Debug, Default)]
    struct RecordingVerbs {
        calls: Mutex<Vec<RecordedCall>>,
    }

    #[async_trait::async_trait]
    impl RunVerbs for RecordingVerbs {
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
            call_number: u64,
            message: &str,
            title: Option<&str>,
            priority: NotifyPriority,
        ) -> Result<bool, Unanswered> {
            self.calls.lock().expect("recording lock").push((
                call_number,
                message.to_owned(),
                title.map(str::to_owned),
                priority,
            ));
            Ok(true)
        }
    }

    #[tokio::test]
    async fn notify_passes_the_message_and_no_credential() {
        let verbs = RecordingVerbs::default();
        let fixture = RunFixture::new();
        let run = fixture.run_reaching(&verbs);
        let slot = no_sandbox();
        let backends = Backends::new(&run, &slot, None);
        let tools = backends.tools(&["notify"]).expect("notify builds");
        let notify = tools.tool("notify").expect("notify present");

        let out = call(
            notify,
            &run,
            json!({
                "message": format!("Deploy finished with {GRAFANA_TOKEN}"),
                "title": format!("Alert {GRAFANA_TOKEN}"),
                "priority": "high"
            }),
        )
        .await;

        assert!(out.error_code.is_none(), "{}", out.text);
        assert_eq!(out.text, "Notification sent.");
        let first_batch = verbs.calls.lock().expect("recording lock").clone();
        assert_eq!(first_batch.len(), 1);
        let (call_number, message, title, priority) =
            first_batch.first().expect("recorded notify call");
        assert_eq!(*call_number, 1);
        assert_eq!(*priority, NotifyPriority::High);
        assert!(!message.contains(GRAFANA_TOKEN), "{message}");
        assert!(message.contains("«secret:"), "{message}");
        let title = title.as_deref().expect("title passed");
        assert!(!title.contains(GRAFANA_TOKEN), "{title}");
        assert!(title.contains("«secret:"), "{title}");

        let low = call(notify, &run, json!({"message": "low", "priority": "low"})).await;
        assert!(low.error_code.is_none(), "{}", low.text);
        let normal = call(notify, &run, json!({"message": "normal"})).await;
        assert!(normal.error_code.is_none(), "{}", normal.text);
        let all_calls = verbs.calls.lock().expect("recording lock").clone();
        assert_eq!(all_calls.len(), 3);
        assert_eq!(all_calls.get(1).map(|c| c.3), Some(NotifyPriority::Low));
        assert_eq!(all_calls.get(2).map(|c| c.3), Some(NotifyPriority::Normal));

        assert!(
            verbs
                .schedules(ScheduleCall::List {
                    starting_after: None
                })
                .await
                .err()
                .is_some()
        );
        assert!(verbs.message(1, "unused", None).await.err().is_some());
    }
}
