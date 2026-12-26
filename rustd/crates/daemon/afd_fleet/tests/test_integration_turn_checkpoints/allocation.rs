//! A capture is allocated only against the head its writer last saw, one at a
//! time, and a replayed Begin returns its plan only while that plan and its
//! writer pin are still live.

use af_core::{error_code, id::Uuid7};
use af_wire::run::{
    CheckpointOperationId, TurnCheckpointAction, TurnCheckpointPinRelease, TurnCheckpointRef,
    TurnCheckpointResponse, TurnWorkspace,
};
use afd_db::test_util::mint_id;

use super::{
    Case, Checked,
    custody::code,
    publication::{command, publish, root},
    valid,
};

async fn plans(case: &Case) -> Checked<i64> {
    let mut connection = case.fixtures.database.acquire().await?;
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM runner.checkpoints WHERE turn_id=$1")
            .bind(&case.acquired.turn_id)
            .fetch_one(&mut *connection)
            .await?,
    )
}

// Value: protects=a writer never forks recovery from a head it did not see, nor
// runs two captures at once; fails_when=Begin drops its expected-head
// comparison or the pending-capture check; why_new=both refusals had no case;
// seam=the production Begin over live Postgres.
#[tokio::test]
async fn a_begin_naming_another_head_or_beside_a_pending_capture_conflicts() -> Checked {
    let case = Case::new().await?;
    let mut stale = case.command();
    if let TurnCheckpointAction::Begin(begin) = &mut stale.action {
        begin.expected_head = Some(CheckpointOperationId(mint_id().as_str().to_owned()));
    }
    assert_eq!(
        code(case.begin(stale).await),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    assert_eq!(plans(&case).await?, 0, "a refused Begin allocates nothing");

    let first = case.begin(case.command()).await?;
    assert_eq!(
        code(case.begin(case.command()).await),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    assert_eq!(case.counts().await?, (1, 1, 2, None));
    assert_eq!(first.generation, 1);
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a lost Begin acknowledgement never revives an expired plan;
// fails_when=replay stops checking the plan's expiry; why_new=the expired
// replay had no case; seam=the production Begin replayed over live Postgres
// after the plan's lifetime passed.
#[tokio::test]
async fn a_replayed_begin_whose_plan_expired_conflicts() -> Checked {
    let case = Case::new().await?;
    let input = case.command();
    let plan = case.begin(input.clone()).await?;
    let mut connection = case.fixtures.database.acquire().await?;
    sqlx::query("UPDATE runner.checkpoints SET expires_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(Uuid7::parse(&plan.checkpoint_id.0)?)
        .execute(&mut *connection)
        .await?;
    drop(connection);
    assert_eq!(
        code(case.begin(input).await),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    assert_eq!(case.counts().await?, (1, 1, 2, None));
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a replayed Begin is answered only to the writer still holding
// custody; fails_when=replay stops proving the writer pin live; why_new=the
// released-writer replay had no case; seam=the production Begin replayed after
// the production PinRelease.
#[tokio::test]
async fn a_replayed_begin_after_its_writer_pin_was_released_conflicts() -> Checked {
    let case = Case::new().await?;
    let store = super::turn_store(&case)?;
    let input = case.command();
    let plan = case.begin(input.clone()).await?;
    let release = valid(command(
        &case,
        TurnCheckpointAction::PinRelease(TurnCheckpointPinRelease {
            checkpoint: TurnCheckpointRef {
                checkpoint_id: plan.checkpoint_id.clone(),
                pin_id: CheckpointOperationId(plan.pin.id.clone()),
            },
        }),
    ))?;
    assert!(matches!(
        store.execute(&case.runs, case.run(), &release).await?,
        TurnCheckpointResponse::PinReleased
    ));
    assert_eq!(
        code(case.begin(input).await),
        Some(error_code::RUN_CHECKPOINT_CONFLICT)
    );
    case.fixtures.cleanup().await;
    Ok(())
}

// Value: protects=a run that paused to ask is resumed from its committed head
// after a person moves the fleet to another model, with no checkpoint refusal;
// fails_when=resume compares the head against the fleet's setup or model
// again; seam=TurnCheckpoints::resume over live Postgres, the fleet's model patched
// between the checkpoint and the resume.
#[tokio::test]
async fn a_questions_answer_resumes_after_the_model_changes() -> Checked {
    let case = Case::new().await?;
    assert_eq!(
        super::turn_store(&case)?
            .resume(&case.runs, case.run())
            .await?,
        None
    );
    let descriptor = publish(
        &case,
        &super::turn_store(&case)?,
        &root(&case, TurnWorkspace::ApiOnly),
    )
    .await?;

    let other_model = mint_id();
    sqlx::query(
        "INSERT INTO model.tenant_models (id, tenant_id, workspace_id, model_name, secret_id, selected, created_at, updated_at) \
         VALUES ($1, $2, NULL, 'fixture-other-model', NULL, false, now(), now())",
    )
    .bind(&other_model)
    .bind(&case.acquired.opened.tenant_id)
    .execute(&mut *case.fixtures.database.acquire().await?)
    .await?;
    case.fixtures
        .set_model(&case.acquired.fleet_id, Some(&other_model))
        .await;

    assert_eq!(
        super::turn_store(&case)?
            .resume(&case.runs, case.run())
            .await?,
        Some(*descriptor),
        "the committed head resumes under the fleet's new model"
    );
    case.fixtures.cleanup().await;
    Ok(())
}
