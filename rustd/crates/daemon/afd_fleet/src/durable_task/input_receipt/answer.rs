//! Input answers reuse event completion and the existing outbound delivery owner.

use crate::{
    Result,
    durable_task::{DurableTasks, guard::RunRow},
    error::query,
    run::{
        Runs,
        delivery::ReplyDestination,
        verdict::{Terminal, Verdict},
    },
};
use af_core::{clock, id::Uuid7};
use af_wire::durable_task::DurableTaskInputReceiptInput;
use afd_outbound::delivery::Delivery;
use sqlx::PgConnection;

pub(super) struct Completion {
    closed: Option<afd_turns::view::Closed>,
    owed: Option<Uuid7>,
    answer: String,
}

pub(super) async fn finish(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    current: &RunRow,
    input: &DurableTaskInputReceiptInput,
) -> Result<Option<Completion>> {
    let source_turn_id = crate::durable_task::guard::wire(&input.source_turn_id)?;
    let rows: Vec<Option<String>> = sqlx::query_scalar(include_str!("sql/answers.sql"))
        .bind(&source_turn_id)
        .bind(&current.fleet_id)
        .bind(&current.workspace_id)
        .fetch_all(&mut *connection)
        .await
        .map_err(query("read every source-item reply delivery"))?;
    if rows.is_empty() || rows.iter().any(Option::is_none) {
        return Ok(None);
    }
    let Some(source) = lock_unowned_source(connection, current, &source_turn_id).await? else {
        return Ok(None);
    };
    let answer = rows.into_iter().flatten().collect::<Vec<_>>().join("\n\n");
    let closed = complete_history(tasks, connection, current, &source, &answer).await?;
    let reply = Runs::reply_destination(connection, &current.fleet_id, &source).await?;
    let owed = owe_reply(tasks, connection, current, &source, &answer, reply.as_ref()).await?;
    sqlx::query(include_str!("sql/settle_source.sql"))
        .bind(&source)
        .bind(&current.fleet_id)
        .bind(&current.workspace_id)
        .execute(connection)
        .await
        .map_err(query(
            "settle an input only after every accepted item has its own reply",
        ))?;
    Ok(Some(Completion {
        closed,
        owed,
        answer,
    }))
}

async fn lock_unowned_source(
    connection: &mut PgConnection,
    current: &RunRow,
    source_turn_id: &Uuid7,
) -> Result<Option<Uuid7>> {
    let live_statuses = [
        af_core::turn::status::QUEUED,
        af_core::turn::status::RECEIVED,
    ];
    let source = sqlx::query_scalar::<_, Uuid7>(include_str!("sql/source.sql"))
        .bind(source_turn_id)
        .bind(&current.fleet_id)
        .bind(&current.workspace_id)
        .bind(live_statuses.as_slice())
        .bind(crate::run::sql::RUN_STATUS_ACTIVE)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query("lock original accepted reply source"))?;
    if source.is_none() {
        // Source turn is owned by an active chat run or already settled; do not
        // overwrite its reply or enqueue a duplicate connector delivery.
        let turn_id = source_turn_id.as_str();
        let event = "input_receipt_source_skipped";
        tracing::debug!(turn_id, event);
    }
    Ok(source)
}

async fn complete_history(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    current: &RunRow,
    source: &Uuid7,
    answer: &str,
) -> Result<Option<afd_turns::view::Closed>> {
    // Same event owner and received/terminal writers as an ordinary run report: the
    // turn keeps the instant intake gave it, so a thread page lists it in place.
    sqlx::query(afd_turns::view::sql::OPEN_FOLDED_EVENTS)
        .bind(&current.fleet_id)
        .bind(std::slice::from_ref(source))
        .bind(&current.source_turn_id)
        .bind(af_core::turn::status::RECEIVED)
        .execute(&mut *connection)
        .await
        .map_err(query("open accepted input history before completing it"))?;
    tasks
        .runs
        .mark_terminal(
            connection,
            &current.fleet_id,
            source,
            Terminal {
                verdict: Verdict::Succeeded,
                response_text: answer,
                tokens: 0,
                wall_ms: 0,
                tool_calls: None,
            },
        )
        .await
}

async fn owe_reply(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    current: &RunRow,
    source: &Uuid7,
    answer: &str,
    reply: Option<&ReplyDestination>,
) -> Result<Option<Uuid7>> {
    let owed = if let Some(reply) = reply {
        tasks
            .runs
            .owe_delivery(
                connection,
                Delivery {
                    fleet_id: &current.fleet_id,
                    workspace_id: &current.workspace_id,
                    provider: reply.provider,
                    destination: &reply.address,
                    turn_id: source,
                    answer,
                },
                clock::now(),
            )
            .await?
    } else {
        None
    };
    Ok(owed)
}

impl Completion {
    pub(super) async fn announce(self, tasks: &DurableTasks) {
        if let Some(closed) = self.closed {
            let publication = tasks
                .runs
                .publish_completion(&closed, Some(&self.answer))
                .await;
            afd_bus::observe_notification(
                &afd_bus::Subject::ThreadItems(closed.row.fleet_id.clone()),
                publication,
            );
        }
        if let Some(owed) = self.owed {
            tasks.runs.wake_delivery(&owed).await;
        }
    }
}
