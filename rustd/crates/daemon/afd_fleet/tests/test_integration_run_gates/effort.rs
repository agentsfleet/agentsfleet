use af_wire::reasoning::{Effort, EffortFallback};
use af_wire::turn::TurnKind;

use super::chat::Chat;
use crate::{seed::PROVIDER, support::Fixtures};

#[tokio::test]
async fn stale_effort_runs_cron_and_webhook_with_the_model_default() {
    let chat = Chat::open_in(Fixtures::create_isolated().await).await;
    let mut connection = chat
        .fixtures
        .database
        .acquire()
        .await
        .expect("a connection");
    let fleet = &chat.fleet;
    sqlx::query("UPDATE fleet.fleets SET reasoning_effort = 'max' WHERE id = $1")
        .bind(fleet)
        .execute(&mut *connection)
        .await
        .expect("seed a stale fleet override");
    assert_default(&chat, TurnKind::Cron).await;

    sqlx::query("UPDATE fleet.fleets SET reasoning_effort = NULL WHERE id = $1")
        .bind(fleet)
        .execute(&mut *connection)
        .await
        .expect("clear the fleet override");
    sqlx::query("UPDATE model.platform_defaults SET reasoning_effort = 'max' WHERE provider = $1")
        .bind(PROVIDER)
        .execute(&mut *connection)
        .await
        .expect("seed a stale shared effort");
    drop(connection);
    assert_default(&chat, TurnKind::Webhook).await;
    chat.fixtures.cleanup().await;
}

async fn assert_default(chat: &Chat, kind: TurnKind) {
    let now = chat.fixtures.enrolled_at();
    let turn = chat.ask(kind, "check reasoning effort", now).await;
    let run = chat.run(&chat.runner, now).await;
    assert_eq!(run.turn_id, turn);
    assert_eq!(run.reasoning_effort, None);
    let notice = EffortFallback {
        requested: Effort::Max,
        default_level: None,
    };
    assert_eq!(run.effort_fallback, Some(notice));
    chat.answer(&chat.runner, &run, "done", now).await;
    let saved: sqlx::types::Json<EffortFallback> = sqlx::query_scalar(
        "SELECT effort_fallback FROM loops.done_turns WHERE id = $1 AND answer_text = 'done'",
    )
    .bind(&turn)
    .fetch_one(
        &mut *chat
            .fixtures
            .database
            .acquire()
            .await
            .expect("a connection"),
    )
    .await
    .expect("the notice survives reload separately from the answer");
    assert_eq!(saved.0, notice);
}
