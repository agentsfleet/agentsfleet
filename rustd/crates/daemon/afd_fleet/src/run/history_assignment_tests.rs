//! Unit tests for assignment history selection.

use af_core::test_util::trace::Capture;
use af_wire::turn::TurnKind;

use super::EVENT_HISTORY_UNAVAILABLE;
use crate::run::{envelope::HeadKind, installed, pull::CheckedFleetWork, start_check, test_dead};

fn checked(head: HeadKind, request_json: &str) -> CheckedFleetWork {
    let mut acquired = test_dead::acquired();
    TurnKind::Continuation
        .as_str()
        .clone_into(&mut acquired.event_type);
    request_json.clone_into(&mut acquired.request_json);
    acquired.opened.head = head;
    CheckedFleetWork {
        reasoning_effort: None,
        attempt_id: test_dead::id(9),
        acquired,
        installed: installed::Installed {
            workspace_id: test_dead::id(2),
            name: "Support triage".to_owned(),
            model_ref: "anthropic/claude-opus-5".to_owned(),
            reasoning_effort: None,
            http_egress: af_fleet_runtime::config::HttpEgress::Restricted,
            package_domains: false,
        },
        event_type: TurnKind::Continuation,
        resolved: afd_credential::provider::Resolved::new(
            afd_billing::Posture::Platform,
            "anthropic".into(),
            "claude-opus-5".into(),
            200_000,
            None,
            af_crypto::secret::SecretString::new("sk-ant-not-a-real-key".to_owned()),
        ),
        billed: start_check::Billed {
            tenant_id: test_dead::id(3),
            posture: afd_billing::Posture::Platform,
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
        },
    }
}

#[tokio::test]
async fn a_task_or_non_question_continuation_never_acquires_a_connection() {
    let capture = Capture::install();
    let plane = test_dead::plane();

    let task_turns = plane
        .assignment_history(
            &checked(
                HeadKind::DurableTask,
                r#"{"durable_task_id":"01924f4e-0000-7000-8000-0000000000a1"}"#,
            ),
            false,
            None,
        )
        .await;
    let plain_turns = plane
        .assignment_history(
            &checked(HeadKind::Plain, r#"{"message":"continue"}"#),
            false,
            None,
        )
        .await;

    assert!(task_turns.is_empty(), "{task_turns:?}");
    assert!(plain_turns.is_empty(), "{plain_turns:?}");
    let failures: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|line| line.field("event") == Some(EVENT_HISTORY_UNAVAILABLE))
        .collect();
    assert!(
        failures.is_empty(),
        "continuation with no question answer must not touch the pool: {failures:?}"
    );
}

#[derive(Debug)]
struct StubThread;

#[async_trait::async_trait]
impl crate::run::history::Thread for StubThread {
    async fn finished_before(
        &self,
        _workspace: &af_core::id::Uuid7,
        _fleet: &af_core::id::Uuid7,
        _at: &crate::run::history::Cursor,
        _after_sequence: Option<i64>,
        _limit: i64,
    ) -> crate::Result<Vec<crate::run::history::FinishedTurn>> {
        Ok(Vec::new())
    }

    async fn calls_of_turns(
        &self,
        _workspace: &af_core::id::Uuid7,
        _fleet: &af_core::id::Uuid7,
        _turns: &[af_core::id::Uuid7],
        _max_bytes: usize,
    ) -> crate::Result<Vec<crate::run::history::CallRow>> {
        Ok(Vec::new())
    }

    fn page_turns(&self) -> i64 {
        1
    }
}

#[tokio::test]
async fn default_thread_reports_no_shared_pool_page_size() {
    use crate::run::history::{Cursor, Thread as _};
    let store = StubThread;
    let id = test_dead::id(1);
    let cursor = Cursor {
        created_at: jiff::Timestamp::UNIX_EPOCH,
        turn_id: id.clone(),
    };
    assert_eq!(format!("{store:?}"), "StubThread");
    assert_eq!(store.page_turns(), 1);
    assert_eq!(
        store.page_turns_for_pool(&afd_db::test_util::unreachable_db()),
        None
    );
    assert!(
        store
            .finished_before(&id, &id, &cursor, None, 1)
            .await
            .is_ok_and(|rows| rows.is_empty())
    );
    assert!(
        store
            .calls_of_turns(&id, &id, &[], 1)
            .await
            .is_ok_and(|rows| rows.is_empty())
    );
}
