//! A turn save over the daemon's ceiling is refused and told to the fleet once
//! per streak; the next save that fits says so.

use af_core::error_code;
use af_wire::run::{TurnCheckpointAction, TurnWorkspace};
use afd_fleet::run::{RunLimits, save_ceilings::SaveCeilings};
use serde_json::json;

use super::{
    Case, Checked,
    custody::code,
    publication::{publish, root},
    sandbox, turn_store,
};

/// A file save's begin with `new_bytes` to upload.
fn files_begin(case: &Case, new_bytes: u64) -> af_wire::run::TurnCheckpointCommand {
    let mut command = case.command();
    if let TurnCheckpointAction::Begin(begin) = &mut command.action {
        begin.workspace = TurnWorkspace::Files {
            toolbox_digest: "a".repeat(64),
            sandbox: sandbox(),
        };
        begin.page_count = 1;
        begin.entry_count = 1;
        begin.logical_bytes = new_bytes;
        begin.new_bytes = new_bytes;
    }
    command
}

/// The size notices of the case's fleet, oldest first.
async fn notices(case: &Case) -> Checked<Vec<serde_json::Value>> {
    let mut connection = case.fixtures.database.acquire().await?;
    let rows: Vec<sqlx::types::Json<serde_json::Value>> = sqlx::query_scalar(
        "SELECT request_json FROM thread.turns WHERE thread_id = $1 AND kind = 'activity'
         AND request_json ->> 'kind' IN ('save_refused_for_size', 'save_resumed')
         ORDER BY created_at, id",
    )
    .bind(&case.acquired.fleet_id)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|mut row| {
            // The instant is the database's own; its presence is the claim.
            if let Some(object) = row.0.as_object_mut() {
                let at = object.remove("first_refused_at");
                assert!(at.is_none_or(|at| at.is_string()));
            }
            row.0
        })
        .collect())
}

// Value: protects=the daemon, not the runner, names a turn save's ceiling, and
// the owner hears of a refused streak once; fails_when=Begin stops comparing
// new_bytes with the ceiling, writes a notice per refusal, or never writes the
// resumed notice; why_new=the ceiling had no case; seam=the production Begin
// and Commit over live Postgres.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_turn_save_over_the_ceiling_is_refused_and_told_once_then_resumed() -> Checked {
    let mut case = Case::new().await?;
    case.runs = case.runs.clone().with_limits(RunLimits {
        save_ceilings: SaveCeilings {
            turn: 100,
            ..SaveCeilings::default()
        },
        ..RunLimits::default()
    });
    for _ in 0..2 {
        assert_eq!(
            code(case.begin(files_begin(&case, 101)).await),
            Some(error_code::RUN_CHECKPOINT_LIMIT)
        );
    }
    assert_eq!(
        case.counts().await?.0,
        0,
        "a refused save allocates nothing"
    );
    assert_eq!(
        notices(&case).await?,
        [
            json!({"kind": "save_refused_for_size", "scope": "turn", "new_bytes": 101, "ceiling_bytes": 100})
        ],
        "one notice per streak"
    );

    let store = turn_store(&case)?;
    let history = root(&case, TurnWorkspace::ApiOnly);
    publish(&case, &store, &history).await?;
    assert_eq!(
        notices(&case).await?,
        [
            json!({"kind": "save_refused_for_size", "scope": "turn", "new_bytes": 101, "ceiling_bytes": 100}),
            json!({"kind": "save_resumed", "scope": "turn"}),
        ],
        "the next save that fits says so"
    );
    case.fixtures.cleanup().await;
    Ok(())
}
