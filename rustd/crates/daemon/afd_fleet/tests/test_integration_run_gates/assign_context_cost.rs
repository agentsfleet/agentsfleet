//! Pool-checkout and statement cost of loading an assignment's context.

use std::borrow::Cow;

use af_observability::metrics::declared::database;
use af_observability::metrics::label::database::{AcquireOutcome, PoolRole};
use af_observability::semconv::{LABEL_OUTCOME, LABEL_ROLE};
use af_observability::test_util::Capture;
use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::turn::TurnKind;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window};

use super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP, first_turn};
use crate::report_seed::SLICE;
use crate::support::Fixtures;

fn api_acquires(metrics: &Capture) -> u64 {
    metrics.histogram_count(
        database::POOL_ACQUIRE_DURATION.wire_name(),
        &[
            (LABEL_ROLE, PoolRole::Api.as_str()),
            (LABEL_OUTCOME, AcquireOutcome::Acquired.as_str()),
        ],
    )
}

fn learned() -> Vec<MemoryDelta<'static>> {
    vec![
        MemoryDelta {
            key: Cow::Borrowed("flaky-test"),
            content: Cow::Borrowed("b fails only under load"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        },
        MemoryDelta {
            key: Cow::Borrowed("owner"),
            content: Cow::Borrowed("the ci channel"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        },
    ]
}

fn assert_follow_up_payload(answer: &serde_json::Value, follow_up_id: &af_core::id::Uuid7) {
    let body = answer.to_string();
    let af_wire::run::TaggedRun::Fleet(run) =
        serde_json::from_str::<af_wire::run::TaggedRun<'_>>(&body).expect("fleet payload");
    assert_eq!(run.event.turn_id.as_ref(), follow_up_id.as_str());
    let history: Vec<(String, String)> = run
        .history
        .into_iter()
        .map(|turn| (turn.message.into_owned(), turn.answer.into_owned()))
        .collect();
    assert_eq!(history, first_turn());
    let mut memory: Vec<(String, String)> = run
        .memory
        .expect("memory window carried")
        .memory
        .into_iter()
        .map(|entry| (entry.key.into_owned(), entry.content.into_owned()))
        .collect();
    memory.sort();
    assert_eq!(
        memory,
        vec![
            (
                "flaky-test".to_owned(),
                "b fails only under load".to_owned()
            ),
            ("owner".to_owned(), "the ci channel".to_owned()),
        ]
    );
}

async fn seed_follow_up_turn(chat: &Chat) -> (af_core::id::Uuid7, afd_fleet::run::Acquired) {
    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        learned(),
        chat.fixtures.after(SLICE),
    )
    .await;
    let follow_up_id = chat
        .ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    let assigned = chat
        .assign(&chat.runner)
        .await
        .expect("follow-up turn assigns");
    (follow_up_id, assigned)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assign_context_shares_one_pool_checkout_sequentially() {
    let metrics = Capture::install();
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;
    let (follow_up_id, assigned) = seed_follow_up_turn(&chat).await;

    let plane = chat.fixtures.plane();
    let acquires_before = api_acquires(&metrics);
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("follow-up run issues")
        .expect("assigned payload");
    let ran = window.close().await;
    let acquires = api_acquires(&metrics) - acquires_before;

    assert_follow_up_payload(&answer, &follow_up_id);
    // `load_assignment_context` runs 5 DB reads here (compaction, finished_before,
    // calls_of_turns, memory.window, share_overlays) on 1 shared connection, dropping
    // total `assign_selected` api checkouts from 14 to 10 while keeping SQL count at 21.
    assert_eq!(
        acquires,
        10,
        "load_assignment_context should reuse one pool checkout (total_sql={}): {:?}",
        ran.total(),
        ran.statements()
    );
    assert_eq!(ran.total(), 21, "{:?}", ran.statements());

    owner.close().await;
    chat.fixtures.cleanup().await;
}
