//! What the fold suites share: sending a message to the held fleet, reading a
//! assignment, reading what a settle left behind, and reporting the held run.
//!
//! Every helper returns its failure instead of panicking, so a test names the
//! step that broke by the `?` that carried it out.

use std::error::Error;

use af_core::id::Uuid7;
use afd_fleet::run::fold::Folds;
use afd_fleet::run::{Committed, Verdict};
use afd_turns::{IncomingTurn, Key, PersonSteer, Producer, Reply, RunFacts, Turns};

use crate::report_commit::{RESPONSE_ACCEPTED, report};
use crate::report_seed::Held;

/// What a test returns: `()`, or the value it read, or the step that failed.
pub(super) type Checked<T = ()> = Result<T, Box<dyn Error>>;

/// What a person sends mid-run.
pub(super) const STEER_JSON: &str = r#"{"message":"actually, use staging"}"#;
/// What [`STEER_JSON`] reads as to the model.
pub(super) const STEER_TEXT: &str = "actually, use staging";
/// What a webhook delivers mid-run.
pub(super) const WEBHOOK_JSON: &str = r#"{"action":"completed","workflow":"ci"}"#;

/// One message admitted to the held fleet.
#[derive(Debug)]
pub(super) struct Sent {
    /// The message's turn id, which is its event id.
    pub(super) id: Uuid7,
    /// Its place in the fleet's order.
    pub(super) sequence: i64,
    /// What a steer meets of the live run (default for any other producer).
    pub(super) run: RunFacts,
}

impl Sent {
    /// This message as an assignment answers it, reading as `text`.
    pub(super) fn assigned(&self, text: &str) -> Assigned {
        Assigned {
            id: self.id.clone(),
            sequence: self.sequence,
            text: text.to_owned(),
        }
    }
}

/// One message an assignment answered.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Assigned {
    pub(super) id: Uuid7,
    pub(super) sequence: i64,
    pub(super) text: String,
}

/// An event row a fold opened: its status, its reply and the run it names.
#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub(super) struct TurnRow {
    pub(super) status: String,
    pub(super) response_text: Option<String>,
    pub(super) resumes_turn_id: Option<Uuid7>,
}

/// Whether a turn is settled, and the event it opened once it has one.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Settlement {
    pub(super) settled: bool,
    pub(super) event: Option<TurnRow>,
}

impl Settlement {
    /// A message nothing has read: unsettled, with no event of its own.
    pub(super) const UNREAD: Self = Self {
        settled: false,
        event: None,
    };
}

/// The workspace the held fleet belongs to.
pub(super) async fn workspace_of(held: &Held) -> Checked<Uuid7> {
    let mut connection = held.fixtures.database.acquire().await?;
    let workspace = sqlx::query_scalar("SELECT workspace_id FROM fleet.fleets WHERE id = $1")
        .bind(&held.fleet)
        .fetch_one(&mut *connection)
        .await?;
    Ok(workspace)
}

/// The actor a person's steer to the held fleet records.
pub(super) fn person() -> String {
    afd_turns::view::steer_actor("fixture-person")
}

/// Admits one message from `producer` to the held fleet: a steer from a
/// person, anything else from the fixture's own actor.
pub(super) async fn send(
    held: &Held,
    workspace: &Uuid7,
    producer: Producer,
    request_json: &str,
) -> Checked<Sent> {
    send_to(held, workspace, producer, request_json, Reply::None).await
}

/// [`send`], owing its reply to `reply`.
pub(super) async fn send_to(
    held: &Held,
    workspace: &Uuid7,
    producer: Producer,
    request_json: &str,
    reply: Reply<'_>,
) -> Checked<Sent> {
    let actor = if producer == Producer::Steer {
        person()
    } else {
        crate::seed::ACTOR.to_owned()
    };
    send_as(held, workspace, producer, &actor, request_json, reply).await
}

/// [`send_to`], recording `actor`.
pub(super) async fn send_as(
    held: &Held,
    workspace: &Uuid7,
    producer: Producer,
    actor: &str,
    request_json: &str,
    reply: Reply<'_>,
) -> Checked<Sent> {
    let turns = Turns::for_tests(
        held.fixtures.database.clone(),
        afd_bus::test_util::unreachable(),
    );
    let admitted = turns
        .admit(IncomingTurn {
            producer,
            key: Key::Unrepeatable,
            fleet: &held.fleet,
            workspace,
            actor,
            event_type: af_wire::turn::TurnKind::Chat,
            request_json,
            reply,
            sender_id: None,
        })
        .await?;
    let pattern = format!("{}%", afd_turns::view::ACTOR_PREFIX);
    let person = PersonSteer {
        machine_actor: afd_turns::view::ACTOR_MACHINE,
        actor_pattern: &pattern,
    };
    // The facts are a steer's: only a steer reads them.
    let run = if producer == Producer::Steer {
        turns
            .run_facts(&held.fleet, &admitted.stored.id, person)
            .await?
    } else {
        RunFacts::default()
    };
    let mut connection = held.fixtures.database.acquire().await?;
    let sequence = sqlx::query_scalar("SELECT sequence FROM loops.active_turns WHERE id = $1")
        .bind(&admitted.stored.id)
        .fetch_one(&mut *connection)
        .await?;
    Ok(Sent {
        id: admitted.stored.id,
        sequence,
        run,
    })
}

/// Stamps `turn` as assigned under `fence`, as a later run's assignment
/// would have.
pub(super) async fn stamp_assignment(held: &Held, turn: &Uuid7, fence: i64) -> Checked {
    let mut connection = held.fixtures.database.acquire().await?;
    sqlx::query("UPDATE loops.active_turns SET input_fence = $2 WHERE id = $1")
        .bind(turn)
        .bind(fence)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

/// Runs one statement that names one turn and changes it.
async fn change(held: &Held, statement: &'static str, turn: &Uuid7) -> Checked {
    let mut connection = held.fixtures.database.acquire().await?;
    sqlx::query(statement)
        .bind(turn)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

/// Settles `turn` the way an earlier run's report would have.
pub(super) async fn settle_directly(held: &Held, turn: &Uuid7) -> Checked {
    change(
        held,
        "WITH moved AS (DELETE FROM loops.active_turns WHERE id = $1 RETURNING *) \
         INSERT INTO loops.done_turns \
           (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
            settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
            durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
                producer, producer_key, payload_digest, request_json, reply_provider, \
                reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                opened_at, interpreted_at, now(), durable_task_id, durable_task_generation, \
                durable_task_activity, durable_task_activity_sequence, (opened_at IS NOT NULL), \
                created_at FROM moved",
        turn,
    )
    .await
}

/// Points the held run at a durable task, or at none.
pub(super) async fn set_run_durable_task(held: &Held, task: Option<&Uuid7>) -> Checked {
    let mut connection = held.fixtures.database.acquire().await?;
    sqlx::query("UPDATE loops.runs SET durable_task_id = $2 WHERE id = $1")
        .bind(&held.issued.run_id)
        .bind(task)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

/// What `runner` is assigned for the held run under `fence`, after `after`.
pub(super) async fn assign(
    held: &Held,
    runner: &Uuid7,
    fence: u64,
    after: i64,
) -> Checked<Vec<Assigned>> {
    let response = held
        .runs
        .assign_folds(runner, &held.issued.run_id, fence, after)
        .await?;
    let assigned = response
        .inputs
        .into_iter()
        .map(|input| {
            Ok(Assigned {
                id: Uuid7::parse(&input.turn_id)?,
                sequence: input.sequence,
                text: input.text.into_owned(),
            })
        })
        .collect::<af_core::error::Result<_>>()?;
    Ok(assigned)
}

/// [`assign`], as the runner holding the run under its own fence.
pub(super) async fn assign_as_holder(held: &Held, after: i64) -> Checked<Vec<Assigned>> {
    assign(held, &held.runner, held.fence.as_u64(), after).await
}

/// Whether `turn` is settled, and the event it opened, if it has.
pub(super) async fn settled(held: &Held, turn: &Uuid7) -> Checked<Settlement> {
    let mut connection = held.fixtures.database.acquire().await?;
    let settled =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM loops.done_turns WHERE id = $1)")
            .bind(turn)
            .fetch_one(&mut *connection)
            .await?;
    let event = sqlx::query_as(
        "SELECT status, NULL::text AS response_text, resumes_turn_id AS resumes_turn_id \
         FROM loops.active_turns WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL \
         UNION ALL \
         SELECT status, answer_text AS response_text, resumes_turn_id AS resumes_turn_id \
         FROM loops.done_turns WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL",
    )
    .bind(&held.fleet)
    .bind(turn)
    .fetch_optional(&mut *connection)
    .await?;
    Ok(Settlement { settled, event })
}

/// Reports the held run with `verdict`, having read through `through`, and
/// answers what the report settled.
pub(super) async fn report_read_through(
    held: &Held,
    through: i64,
    verdict: Verdict<'_>,
) -> Checked<Folds> {
    let run = held
        .runs
        .load_for_report(&held.issued.run_id, &held.runner)
        .await?
        .ok_or("the held run loads for its report")?;
    let mut terminal = report(
        &held.issued.run_id,
        &held.runner,
        &run,
        (&held.run_key, &held.pricing),
        RESPONSE_ACCEPTED,
        held.now,
    );
    terminal.outcome.verdict = verdict;
    terminal.folded_through_sequence = Some(through);
    match held.runs.commit_report(terminal).await? {
        Committed::Settled { folds, .. } => Ok(folds),
        Committed::AlreadySettled | Committed::Fenced { .. } => {
            Err("the only holder of this fleet cannot be fenced out".into())
        }
    }
}

/// Makes the held run's own message a reply in `address`, a Slack thread.
pub(super) async fn address_head(held: &Held, address: &str) -> Checked {
    let mut connection = held.fixtures.database.acquire().await?;
    sqlx::query(
        "UPDATE loops.active_turns SET reply_provider = $2, reply_address = $3 WHERE id = $1",
    )
    .bind(&held.turn_id)
    .bind(afd_connector::Provider::Slack.id())
    .bind(address)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Installs Slack team `team` in the held fleet's workspace and links `person`
/// to a member of its tenant, as the OAuth callback would.
pub(super) async fn link_slack_person(
    held: &Held,
    _workspace: &Uuid7,
    team: &str,
    person: &str,
) -> Checked {
    let user = afd_db::test_util::mint_id();
    let subject = format!("person-{user}");
    let mut connection = held.fixtures.database.acquire().await?;
    afd_db::test_util::UserSeed::new(
        &user,
        &held.tenant,
        &subject,
        &format!("{user}@example.test"),
    )
    .insert(&mut *connection)
    .await?;
    sqlx::query(
        "INSERT INTO connector.installs (id, provider, external_account_id, tenant_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, now(), now())",
    )
    .bind(afd_db::test_util::mint_id())
    .bind(afd_connector::Provider::Slack.id())
    .bind(team)
    .bind(&held.tenant)
    .execute(&mut *connection)
    .await?;
    let linked =
        afd_connector::grant::link_person(&mut connection, &held.tenant, team, person, &subject)
            .await?;
    if linked == 1 {
        Ok(())
    } else {
        Err("the person's link was not written".into())
    }
}
