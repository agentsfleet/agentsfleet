//! A separate accepted source completes only after every item has an immutable answer.

use af_core::{error_code, id::Uuid7};
use af_wire::{
    durable_task::{
        DecisionDurableTaskVersion, DurableTaskInputMode, DurableTaskInputReceiptInput,
        DurableTaskLimits,
    },
    turn::TurnKind,
};
use afd_connector::Provider;
use afd_fleet::durable_task::{DurableTaskBinding, DurableTaskLifecycle as _};
use afd_turns::{IncomingTurn, Key, Producer, Reply};
use serde_json::{Value, json};

use super::fixture::{Case, GOALS, exercise};

const THREAD: &str =
    r#"{"team_id":"T024BE7LD","channel_id":"C0123456789","thread_ts":"1700000000.000100"}"#;
const ANSWER: &str =
    "First answer: café\n\nQueued: Prevent duplicate bookmarks in PR 102\n\nThird answer: repaired";

#[tokio::test]
async fn separate_source_answers_complete_in_original_order_without_a_destination() {
    exercise(async |case| scenario(case, Reply::None).await).await;
}

#[tokio::test]
async fn separate_source_answers_owe_one_reply_to_the_original_destination() {
    exercise(async |case| {
        scenario(
            case,
            Reply::To {
                connector: Provider::Slack.id(),
                address: THREAD,
            },
        )
        .await;
    })
    .await;
}

async fn scenario(case: &Case, reply: Reply<'_>) {
    let source = source(case, reply).await;
    let plan = Case::source_plan(
        source.clone(),
        &"a".repeat(64),
        3,
        DurableTaskLimits::default(),
    );
    let bindings = case
        .tasks
        .bind(case.run(), &plan)
        .await
        .expect("accepted separate source");
    assert_eq!(bindings.items.len(), 3);
    interpreted(case, &source).await;
    let before_run = payload(case).await;
    let mut accepted = Vec::new();
    for (index, item) in bindings.items.iter().enumerate().rev() {
        let input = receipt(case, &source, item, index);
        let result = case
            .tasks
            .accept_input(case.run(), &input)
            .await
            .expect("item answer");
        assert!(!result.replayed);
        assert_eq!(result.item_id, item.item_id.to_string());
        assert_eq!(result.mode, input.mode);
        assert_eq!(result.covered_input_sequence, Some(0));
        accepted.push(input);
        if index != 0 {
            assert_pending(case, &source).await;
        }
    }
    let saved = assert_completed(case, &source, reply).await;
    replay(case, &accepted).await;
    refuse_replacement(case, accepted.first().expect("three accepted receipts")).await;
    assert_eq!(assert_completed(case, &source, reply).await, saved);
    assert_eq!(
        payload(case).await,
        before_run,
        "answering input does not settle its owning execution"
    );
}

async fn source(case: &Case, reply: Reply<'_>) -> Uuid7 {
    let key = afd_db::test_util::mint_id();
    let actor = afd_turns::view::steer_actor("native_durable_task_owner");
    let request = json!({"message": GOALS.join("; ")}).to_string();
    let admitted = case
        .turns
        .admit(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated(key.as_str()),
            fleet: &case.scope.fleet_id,
            workspace: &case.scope.workspace_id,
            actor: &actor,
            event_type: TurnKind::Chat,
            request_json: &request,
            reply,
            sender_id: None,
        })
        .await
        .expect("separate human source with original reply destination");
    let source = admitted.stored.id.clone();
    assert_ne!(source.as_str(), case.held.turn_id);
    case.assign(&source).await;
    source
}

fn receipt(
    case: &Case,
    source: &Uuid7,
    item: &DurableTaskBinding,
    index: usize,
) -> garde::Valid<DurableTaskInputReceiptInput> {
    let (mode, response) = match index {
        0 => (
            DurableTaskInputMode::Answered,
            Some("First answer: café".to_owned()),
        ),
        1 => (DurableTaskInputMode::Queued, None),
        _ => (
            DurableTaskInputMode::Answered,
            Some("Third answer: repaired".to_owned()),
        ),
    };
    garde::Unvalidated::new(DurableTaskInputReceiptInput {
        fencing_token: case.run().fencing_token,
        operation_id: afd_db::test_util::mint_id().into(),
        source_turn_id: source.to_string(),
        item_id: item.item_id.to_string(),
        durable_task: Some(DecisionDurableTaskVersion {
            durable_task_id: item
                .durable_task_id
                .as_ref()
                .expect("accepted goal")
                .to_string(),
            generation: 1,
        }),
        mode,
        response_text: response,
    })
    .validate()
    .expect("bounded answer receipt")
}

async fn assert_pending(case: &Case, source: &Uuid7) {
    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("completion observer");
    let state: (bool, i64, i64) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM exec.messages WHERE id=$1), \
         (SELECT count(*) FROM exec.inbox WHERE fleet_id=$2 AND id=$1 AND opened_at IS NOT NULL) \
         + (SELECT count(*) FROM exec.messages WHERE fleet_id=$2 AND id=$1), \
         (SELECT count(*) FROM thread.deliveries WHERE fleet_id=$2 AND turn_id=$1)",
    )
    .bind(source)
    .bind(&case.scope.fleet_id)
    .fetch_one(&mut *connection)
    .await
    .expect("incomplete source");
    assert_eq!(
        state,
        (false, 0, 0),
        "one missing answer prevents completion and delivery"
    );
}

async fn assert_completed(case: &Case, source: &Uuid7, reply: Reply<'_>) -> Value {
    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("completed source observer");
    let events: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(e) FROM exec.messages e WHERE fleet_id=$1 AND id=$2 AND opened_at IS NOT NULL",
    )
    .bind(&case.scope.fleet_id)
    .bind(source)
    .fetch_all(&mut *connection)
    .await
    .expect("original event");
    assert_eq!(events.len(), 1);
    let event = events.first().expect("one completed event");
    assert_event(event);
    let settled: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM exec.messages WHERE id=$1)")
            .bind(source)
            .fetch_one(&mut *connection)
            .await
            .expect("settled original source");
    assert!(settled);
    let deliveries: Vec<(String, Option<String>, String)> = sqlx::query_as("SELECT provider,destination,answer FROM thread.deliveries WHERE fleet_id=$1 AND turn_id=$2")
        .bind(&case.scope.fleet_id).bind(source).fetch_all(&mut *connection).await.expect("original reply deliveries");
    let expected = match reply {
        Reply::To { connector, address } => vec![(
            connector.to_owned(),
            Some(address.to_owned()),
            ANSWER.to_owned(),
        )],
        _ => Vec::new(),
    };
    assert_eq!(deliveries, expected);
    event.clone()
}

async fn payload(case: &Case) -> Value {
    sqlx::query_scalar("SELECT to_jsonb(l) FROM exec.attempts l WHERE id=$1")
        .bind(&case.held.run_key)
        .fetch_one(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("owning run observer"),
        )
        .await
        .expect("original execution run")
}

async fn refuse_replacement(case: &Case, original: &DurableTaskInputReceiptInput) {
    let mut replacement = original.clone();
    replacement.operation_id = afd_db::test_util::mint_id().into();
    replacement.response_text =
        Some("Replacement must not reach the original conversation".to_owned());
    let replacement = garde::Unvalidated::new(replacement)
        .validate()
        .expect("bounded conflicting answer");
    let error = case
        .tasks
        .accept_input(case.run(), &replacement)
        .await
        .expect_err("first answer is immutable");
    assert_eq!(error.code(), error_code::DURABLE_TASK_REPLAY_CONFLICT);
}

async fn replay(case: &Case, accepted: &[garde::Valid<DurableTaskInputReceiptInput>]) {
    for input in accepted {
        let result = case
            .tasks
            .accept_input(case.run(), input)
            .await
            .expect("exact receipt replay");
        assert!(result.replayed);
        assert_eq!(result.item_id, input.item_id);
        assert_eq!(result.mode, input.mode);
        assert_eq!(result.covered_input_sequence, Some(0));
    }
}

fn assert_event(event: &Value) {
    assert_eq!(
        event.get("actor"),
        Some(&json!(afd_turns::view::steer_actor(
            "native_durable_task_owner"
        )))
    );
    assert_eq!(
        event.get("request_json"),
        Some(&json!({"message": GOALS.join("; ")}))
    );
    assert_eq!(event.get("kind"), Some(&json!(TurnKind::Chat.as_str())));
    assert_eq!(
        event.get("status"),
        Some(&json!(af_core::turn::status::PROCESSED))
    );
    assert_eq!(event.get("answer_text"), Some(&json!(ANSWER)));
    assert_eq!(event.get("token_count"), Some(&json!(0)));
    assert_eq!(event.get("wall_ms"), Some(&json!(0)));
}

async fn interpreted(case: &Case, source: &Uuid7) {
    // The binding marked the source turn interpreted, which an answer receipt
    // needs to complete it.
    let written: bool = sqlx::query_scalar(
        "SELECT COALESCE((SELECT interpreted_at IS NOT NULL FROM exec.inbox WHERE id=$1), \
         (SELECT interpreted_at IS NOT NULL FROM exec.messages WHERE id=$1), false)",
    )
    .bind(source)
    .fetch_one(
        &mut *case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("source turn observer"),
    )
    .await
    .expect("the source turn reads");
    assert!(written, "the source turn is marked interpreted");
}
