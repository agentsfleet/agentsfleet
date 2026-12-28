//! Pool-checkout and statement cost of loading an assignment's context.

mod delivery_metadata;
mod delivery_seed;
mod judged_seed;
mod judged_tasks;
mod pool_checkout;

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::turn::TurnKind;
use afd_fleet::run::Acquired;

use super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP};
use crate::report_seed::SLICE;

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

async fn seed_follow_up_turn(chat: &Chat) -> (Uuid7, Acquired) {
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
