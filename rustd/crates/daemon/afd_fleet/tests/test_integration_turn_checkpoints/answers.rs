//! A question's answer runs on the checkpoint of the turn that first asked,
//! however many answers on the way asked again.

use af_core::id::Uuid7;
use af_core::turn::status;
use af_wire::run::TurnWorkspace;
use af_wire::turn::TurnKind;
use afd_db::test_util::mint_id;
use afd_turns::{IncomingTurn, Key, Producer, Reply, Turns};

use super::{
    Case, Checked,
    publication::{publish, root},
};

/// Moves `case`'s run onto a new answer resuming `asked`, as an answered
/// question's continuation is written, and returns the answer.
async fn answer(case: &Case, asked: &Uuid7) -> Checked<Uuid7> {
    let answer = mint_id();
    let mut connection = case.fixtures.database.acquire().await?;
    sqlx::query(
        "INSERT INTO loops.active_turns (id, thread_id, fleet_id, workspace_id, kind, actor, status, producer, \
           producer_key, payload_digest, request_json, resumes_turn_id, run_fence, created_at, \
           updated_at) \
         SELECT $1, thread_id, fleet_id, workspace_id, $2, actor, status, $3, $4, payload_digest, \
           request_json, id, run_fence, created_at, updated_at \
         FROM loops.active_turns WHERE id = $5",
    )
    .bind(&answer)
    .bind(TurnKind::Continuation.as_str())
    .bind(Producer::QuestionAnswer.as_str())
    .bind(mint_id().as_str().to_owned())
    .bind(asked)
    .execute(&mut *connection)
    .await?;
    sqlx::query("UPDATE loops.runs SET turn_id = $2 WHERE id = $1")
        .bind(&case.issued.run_id)
        .bind(&answer)
        .execute(&mut *connection)
        .await?;
    Ok(answer)
}

// Value: protects=an answer to a question its answer's run asked restores what
// that run saved; fails_when=the owner read stops at the turn the answer
// resumes; why_new=every answer case resumed a turn that asked first;
// seam=TurnCheckpoints::resume over live Postgres, the run moved onto each answer.
#[tokio::test]
async fn a_second_answer_restores_what_the_first_answer_saved() -> Checked {
    let case = Case::new().await?;
    let store = super::turn_store(&case)?;
    let first = answer(&case, &case.acquired.turn_id).await?;
    let saved = publish(&case, &store, &root(&case, TurnWorkspace::ApiOnly)).await?;
    answer(&case, &first).await?;

    let (owner_turn, resumed) = super::turn_store(&case)?
        .resume_with_owner(&case.runs, case.run())
        .await?;
    assert_eq!(
        owner_turn, case.acquired.turn_id,
        "resume_with_owner returns the root asking turn across chained answers"
    );
    assert_eq!(
        resumed,
        Some(*saved),
        "the second answer resumes the head the first answer's run saved"
    );
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a resume cycle cannot hang or misdirect the owner read;
// fails_when=the walk over resumes_turn_id has no cycle guard; why_new=every
// answer case walked an acyclic chain; seam=TurnCheckpoints::resume over live
// Postgres, two answers resuming each other.
#[tokio::test]
async fn answers_that_resume_each_other_end_the_walk() -> Checked {
    let case = Case::new().await?;
    let store = super::turn_store(&case)?;
    let first = answer(&case, &case.acquired.turn_id).await?;
    publish(&case, &store, &root(&case, TurnWorkspace::ApiOnly)).await?;
    let second = answer(&case, &first).await?;
    sqlx::query("UPDATE loops.active_turns SET resumes_turn_id = $2 WHERE id = $1")
        .bind(&first)
        .bind(&second)
        .execute(&mut *case.fixtures.database.acquire().await?)
        .await?;

    assert_eq!(
        super::turn_store(&case)?
            .resume(&case.runs, case.run())
            .await?,
        None,
        "the cycle ends on the first answer, which saved nothing"
    );
    case.fixtures.cleanup().await;
    Ok(())
}

#[tokio::test]
async fn admit_stamps_root_turn_id_across_chained_continuations_and_done_turns() -> Checked {
    let case = Case::new().await?;
    let turns = Turns::for_tests(
        case.fixtures.database.clone(),
        afd_bus::test_util::unreachable(),
    );
    let suffix = mint_id();
    let k0 = format!("root-turn-id-chain-root-{suffix}");
    let k1 = format!("root-turn-id-chain-1-{suffix}");
    let k2 = format!("root-turn-id-chain-2-{suffix}");
    let root_turn = turns
        .admit_runnable(IncomingTurn {
            producer: Producer::Steer,
            key: Key::Repeated(&k0),
            fleet: &case.acquired.fleet_id,
            workspace: &case.acquired.workspace_id,
            actor: "steer:fixture",
            event_type: TurnKind::Chat,
            request_json: r#"{"message":"start chain"}"#,
            reply: Reply::None,
            sender_id: None,
        })
        .await?
        .stored
        .id;
    let first_answer = turns
        .admit_runnable(IncomingTurn {
            producer: Producer::QuestionAnswer,
            key: Key::Repeated(&k1),
            fleet: &case.acquired.fleet_id,
            workspace: &case.acquired.workspace_id,
            actor: "continuation:root",
            event_type: TurnKind::Continuation,
            request_json: r#"{"message":"first answer"}"#,
            reply: Reply::Inherit {
                turn_id: &root_turn,
            },
            sender_id: None,
        })
        .await?
        .stored
        .id;
    let second_answer = turns
        .admit_runnable(IncomingTurn {
            producer: Producer::QuestionAnswer,
            key: Key::Repeated(&k2),
            fleet: &case.acquired.fleet_id,
            workspace: &case.acquired.workspace_id,
            actor: "continuation:first",
            event_type: TurnKind::Continuation,
            request_json: r#"{"message":"second answer"}"#,
            reply: Reply::Inherit {
                turn_id: &first_answer,
            },
            sender_id: None,
        })
        .await?
        .stored
        .id;

    let mut conn = case.fixtures.database.acquire().await?;
    for turn in [&root_turn, &first_answer, &second_answer] {
        let stamped: Option<Uuid7> =
            sqlx::query_scalar("SELECT root_turn_id FROM loops.active_turns WHERE id = $1")
                .bind(turn)
                .fetch_one(&mut *conn)
                .await?;
        assert_eq!(stamped.as_ref(), Some(&root_turn));
    }
    sqlx::query(afd_turns::view::sql::UPDATE_TURN_RESULT)
        .bind(&case.acquired.fleet_id)
        .bind(&root_turn)
        .bind(status::WAITING)
        .bind("need input")
        .bind(10_i64)
        .bind(50_i64)
        .bind(Option::<&str>::None)
        .bind(status::QUEUED)
        .bind(Option::<&str>::None)
        .bind("pending")
        .bind(Option::<&str>::None)
        .bind(status::WAITING)
        .bind(TurnKind::Continuation.as_str())
        .fetch_one(&mut *conn)
        .await?;
    let archived_root: Option<Uuid7> =
        sqlx::query_scalar("SELECT root_turn_id FROM loops.done_turns WHERE id = $1")
            .bind(&root_turn)
            .fetch_one(&mut *conn)
            .await?;
    assert_eq!(archived_root.as_ref(), Some(&root_turn));
    let resolved_root: Uuid7 = sqlx::query_scalar("SELECT loops.root_asking_turn($1, $2, $3)")
        .bind(&case.acquired.fleet_id)
        .bind(&second_answer)
        .bind(Producer::QuestionAnswer.as_str())
        .fetch_one(&mut *conn)
        .await?;
    assert_eq!(resolved_root, root_turn);
    drop(conn);
    case.fixtures.cleanup().await;
    Ok(())
}
