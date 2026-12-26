//! Prove the entire incorporated conversation prefix before publication or adoption.

use af_core::id::Uuid7;
use af_wire::run::FoldRef;

use super::{TurnCheckpointRefusal, guard::TurnRunGuard, root, row::Plan};
use crate::{Result, error::query};

#[derive(sqlx::FromRow)]
struct FoldRow {
    id: Uuid7,
    sequence: i64,
    input_run_id: Option<Uuid7>,
    input_fence: Option<i64>,
    foldable: bool,
}

pub(super) async fn validate(
    owner: &mut TurnRunGuard<'_>,
    folds: &[FoldRef],
    writer: Option<(&Uuid7, i64)>,
) -> Result<Vec<Uuid7>> {
    let expected = root::fold_ids(folds)?;
    let Some(last) = folds.last() else {
        return Ok(expected);
    };
    let pattern = format!("{}%", afd_turns::view::ACTOR_PREFIX);
    let actual: Vec<FoldRow> = sqlx::query_as(include_str!("sql/validate_folds.sql"))
        .bind(&owner.current.turn_id)
        .bind(&owner.current.fleet_id)
        .bind(&owner.current.workspace_id)
        .bind(last.sequence)
        // One more than the save names, so an input it missed is seen.
        .bind(i64::try_from(folds.len()).map_or(i64::MAX, |named| named.saturating_add(1)))
        .bind(afd_turns::Producer::Steer.as_str())
        .bind(afd_turns::view::ACTOR_MACHINE)
        .bind(pattern)
        .bind(afd_turns::Producer::SlackMention.as_str())
        .bind(afd_connector::Provider::Slack.id())
        .bind(afd_connector::slack::PERSON_ACTOR_PATTERN)
        .bind(afd_connector::slack::PERSON_ACTOR_SEPARATOR)
        .bind(afd_turns::Producer::DurableTaskReport.as_str())
        .fetch_all(&mut *owner.tx)
        .await
        .map_err(query("lock and validate exact checkpoint-covered inputs"))?;
    owner.fresh().await?;
    if actual.len() != folds.len()
        || actual.iter().zip(folds).any(|(row, saved)| {
            row.id.as_str() != saved.turn_id.0
                || row.sequence != saved.sequence
                || !row.foldable
                || writer.is_some_and(|(run, fence)| {
                    row.input_run_id.as_ref() != Some(run) || row.input_fence != Some(fence)
                })
                || row
                    .input_fence
                    .is_some_and(|fence| fence > owner.current.fence)
        })
    {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    Ok(expected)
}

pub(super) async fn adopt(owner: &mut TurnRunGuard<'_>, plan: &Plan) -> Result<Vec<FoldRef>> {
    let folds = plan.folds()?;
    let ids = validate(owner, &folds, None).await?;
    // `validate` locked every covered row and proved it foldable at or below
    // this fence, which are the statement's own conditions, so it moves all.
    sqlx::query(include_str!("sql/adopt_folds.sql"))
        .bind(&ids)
        .bind(&owner.current.id)
        .bind(owner.current.fence)
        .bind(&owner.current.fleet_id)
        .bind(&owner.current.workspace_id)
        .execute(&mut *owner.tx)
        .await
        .map_err(query(
            "adopt only authenticated checkpoint input membership",
        ))?;
    Ok(folds)
}
