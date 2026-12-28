//! Unit tests for durable task source identity and message extraction.
#![expect(
    clippy::expect_used,
    reason = "test: an unmet precondition should fail the test loudly"
)]

use af_wire::durable_task::DurableTaskInputAction;
use afd_turns::Producer;

use super::{Source, check, check_start, human_task_source};

fn steer_from(actor: &str) -> Source {
    Source {
        actor: actor.to_owned(),
        producer: Producer::Steer.as_str().to_owned(),
        slack_person_allowed: false,
        request_json: r#"{"message":"fix it"}"#.to_owned(),
        reply_provider: None,
        reply_address: None,
        input_run_id: None,
        input_fence: None,
        interpreted: false,
    }
}

/// A fleet's steer carries the steer producer, and still
/// cannot start a durable task, which only a person's message or task
/// report may.
#[test]
fn check_start_refuses_a_fleet_actor() {
    let fleet = steer_from("fleet:0190d5c2-7e1a-7000-8000-00000000f001");
    let refused = check_start(&fleet).expect_err("a fleet's steer is not a person's");
    assert_eq!(
        refused.code(),
        af_core::error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
        "the refusal is the disallowed-source one"
    );
    check_start(&steer_from("steer:user_2abc")).expect("a person's steer may start a task");
    let report = Source {
        producer: Producer::DurableTaskReport.as_str().to_owned(),
        ..steer_from("durable_task:0190d5c2-7e1a-7000-8000-00000000f001")
    };
    check_start(&report).expect("a task stop report may start or steer a task");
}

fn mention(allowed: bool, request_json: &str) -> Source {
    Source {
        producer: Producer::SlackMention.as_str().to_owned(),
        slack_person_allowed: allowed,
        request_json: request_json.to_owned(),
        ..steer_from("slack:T0001:U0001")
    }
}

// Value: protects=a Slack mention starts a durable task only when the
// workspace allows that person; fails_when=the mention arm accepts every
// mention or refuses every one; why_new=the Slack arm of the human check had
// no case; seam=the source check every task acceptance runs.
#[test]
fn a_slack_mention_counts_as_human_only_for_an_allowed_person() {
    let body = r#"{"human_message":"rerun the flaky check"}"#;
    check_start(&mention(true, body)).expect("an allowed person's mention is human");
    let refused = check_start(&mention(false, body))
        .expect_err("a mention from a person the workspace has not allowed is refused");
    assert_eq!(
        refused.code(),
        af_core::error_code::DURABLE_TASK_INPUT_AMBIGUOUS
    );
}

// Value: protects=a Slack mention's task text is the person's own message,
// and a body without one is a fault, not an empty goal; fails_when=the
// mention body is read as a steer's `message` or a malformed body reads as
// empty text; why_new=the Slack arm of the message reader had no case;
// seam=the reader acceptance and the input page both call.
#[test]
fn a_slack_mention_reads_its_human_message_and_refuses_a_body_without_one() {
    let source = mention(true, r#"{"human_message":"Préserve the café title 🦉"}"#);
    assert_eq!(
        source.message().expect("a mention carries its message"),
        "Préserve the café title 🦉"
    );
    for body in [r#"{"message":"a steer's field"}"#, "not json", ""] {
        let unreadable = mention(true, body)
            .message()
            .expect_err("a mention body without its human message is refused");
        assert_eq!(
            unreadable.code(),
            af_core::error_code::INTERNAL_DB_QUERY,
            "{body:?}"
        );
    }
    assert_eq!(
        steer_from("steer:user_2abc")
            .message()
            .expect("a steer reads its message"),
        "fix it"
    );
}

// Value: protects=server-derived task_source uses Slack's human_message
// UTF-8 byte length (not the longer composed message text) and returns None
// for fleet or disallowed actors; fails_when=composed length is measured or
// non-human actors receive a task_source; seam=human_task_source.
#[test]
fn human_task_source_uses_slack_human_message_bytes_and_refuses_non_human() {
    let id = af_core::id::Uuid7::parse("01960000-0000-7000-8000-000000000001").expect("valid uuid");
    let mention_body =
        r#"{"message":"[Slack #ops] <@U1>: fix PR #11","human_message":"fix PR #11"}"#;
    let slack_source = human_task_source(
        &id,
        "slack:T0001:U0001",
        Producer::SlackMention.as_str(),
        true,
        mention_body,
    )
    .expect("allowed Slack mention yields task_source");
    assert_eq!(slack_source.turn_id, id.as_str());
    assert_eq!(slack_source.bytes, "fix PR #11".len());

    assert!(
        human_task_source(
            &id,
            "slack:T0001:U0001",
            Producer::SlackMention.as_str(),
            false,
            mention_body,
        )
        .is_none()
    );
    assert!(
        human_task_source(
            &id,
            "fleet:other-fleet",
            Producer::Steer.as_str(),
            false,
            r#"{"message":"fix PR #11"}"#,
        )
        .is_none()
    );
}

#[test]
fn should_admit_webhook_cron_and_github_app_as_task_sources() {
    for (producer, actor) in [
        (Producer::Webhook, "webhook:sentry"),
        (Producer::ScheduleFire, "schedule:nightly"),
        (Producer::TimerFire, "timer:followup"),
        (Producer::WebhookApp, "github:pull_request"),
    ] {
        let source = Source {
            producer: producer.as_str().to_owned(),
            ..steer_from(actor)
        };
        check(&source, [DurableTaskInputAction::NewWork].into_iter())
            .expect("event can start work");
        let refused = check(&source, [DurableTaskInputAction::Steer].into_iter())
            .expect_err("event cannot steer");
        assert_eq!(
            refused.code(),
            af_core::error_code::DURABLE_TASK_INPUT_AMBIGUOUS
        );
    }
}
