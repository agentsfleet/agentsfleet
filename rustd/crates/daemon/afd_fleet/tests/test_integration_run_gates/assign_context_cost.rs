//! Pool-checkout and statement cost of loading an assignment's context.

use std::borrow::Cow;

use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::turn::TurnKind;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Window};

use super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP, first_turn};
use crate::report_seed::SLICE;
use crate::support::Fixtures;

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
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let chat = Chat::open_in(fixtures).await;
    let (follow_up_id, assigned) = seed_follow_up_turn(&chat).await;

    let plane = chat.fixtures.plane();
    let acquires_before = chat.fixtures.database.acquires();
    let window = Window::open(&owner).await;
    let answer = plane
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("follow-up run issues")
        .expect("assigned payload");
    let ran = window.close().await;
    let acquires = chat.fixtures.database.acquires() - acquires_before;

    assert_follow_up_payload(&answer, &follow_up_id);
    // `load_assignment_context` runs 5 DB reads on 1 shared connection, `Runs::issue`
    // reuses its transaction connection to arm `ExpiryReaper`, and lock-free provider
    // resolution reads metadata + sealed envelope in 1 MVCC query (down from 4 + 4 tx
    // control RTs), keeping `assign_selected` at 9 api checkouts and 18 SQL statements.
    assert_eq!(
        acquires,
        9,
        "assign_selected should reuse shared pool checkouts (total_sql={}): {:?}",
        ran.total(),
        ran.statements()
    );
    assert_eq!(ran.total(), 18, "{:?}", ran.statements());

    owner.close().await;
    chat.fixtures.cleanup().await;
}
