use af_core::turn::label;
use af_wire::turn::TurnKind;

use super::{STATUS_GATE_BLOCKED, chat::Chat, terminal_of};
use crate::{seed::PROVIDER, support::Fixtures};

#[tokio::test]
async fn stale_effort_blocks_cron_and_webhook_before_dispatch_and_billing() {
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
    assert_refused(&chat, TurnKind::Cron, label::FLEET_EFFORT_UNAVAILABLE).await;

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
    assert_refused(&chat, TurnKind::Webhook, label::PLATFORM_EFFORT_UNAVAILABLE).await;
    chat.fixtures.cleanup().await;
}

async fn assert_refused(chat: &Chat, kind: TurnKind, reason: &str) {
    let fixtures = &chat.fixtures;
    let now = fixtures.enrolled_at();
    let turn = chat.ask(kind, "check reasoning effort", now).await;
    let claimed = chat
        .assign(&chat.runner)
        .await
        .expect("the turn can be claimed");
    let run = fixtures
        .plane()
        .assign_selected(claimed, &chat.runner, now)
        .await
        .expect("a stale effort ends the turn cleanly");
    assert!(run.is_none(), "no run dispatched for {kind:?}");
    assert_eq!(
        terminal_of(fixtures, &chat.fleet, &turn).await,
        Some((STATUS_GATE_BLOCKED.to_owned(), reason.to_owned()))
    );
    let activity: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM loops.runs WHERE turn_id = $1), \
                (SELECT count(*) FROM billing.usage_events WHERE turn_id = $1)",
    )
    .bind(&turn)
    .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
    .await
    .expect("read dispatch and usage for the refused turn");
    assert_eq!(activity, (0, 0));
}
