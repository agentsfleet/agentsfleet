//! Ordinary allocation uses the real run issuer and API-role PostgreSQL store.

mod allocation;
mod answers;
mod authority;
mod chains;
mod collection;
mod commits;
mod custody;
mod custody_files;
mod expiry;
mod files;
mod folded;
mod garbage;
mod key_faults;
mod key_fixture;
mod lane_mutations_fence;
mod lifecycle;
mod lock_clock_expiry;
mod manifest;
mod manifest_batching;
mod no_read_back;
mod objects;
mod page_writes;
mod publication;
mod publication_failure;
mod replacement;
mod retirement;
mod rollout;
mod save_ceilings;
mod storage;
mod storage_refusals;
mod workspace_keys;
use crate::test_integration_durable_tasks::decisions::checkpoint_server as storage_server;

use af_core::{error_code, id::Uuid7};
use af_wire::durable_task::CheckpointCipher;
use af_wire::run::{
    CheckpointOperationId, TurnCheckpointAction, TurnCheckpointBegin, TurnCheckpointCommand,
    TurnCheckpointPlan, TurnWorkspace,
};
use afd_fleet::run::{Acquired, Billed, Issued, Runs, turn_checkpoint::TurnRun};
use key_fixture::{keys_under, turn_store};

use crate::{seed, support::Fixtures};

type Checked<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct Case {
    fixtures: Fixtures,
    runs: Runs,
    runner: Uuid7,
    foreign: Uuid7,
    acquired: Acquired,
    issued: Issued,
}

impl Case {
    async fn new() -> Checked<Self> {
        Self::with_fixtures(Fixtures::create().await).await
    }

    async fn with_fixtures(fixtures: Fixtures) -> Checked<Self> {
        let seeded = seed::seeded::<2>(&fixtures).await;
        let [runner, foreign] = seeded.runners;
        let runs = fixtures.runs();
        fixtures
            .seed_wallet(&seeded.tenant, crate::report_seed::DEEP_POOL)
            .await;
        let acquired = required(seed::select_fleet(&runs, &runner, &seeded.fleet).await)?;
        let issued = required(
            runs.issue(
                &runner,
                &acquired,
                Billed {
                    tenant_id: &seeded.tenant,
                    posture: seed::POSTURE,
                    provider: seed::PROVIDER,
                    model: seed::MODEL,
                },
                fixtures.enrolled_at(),
            )
            .await?
            .ok(),
        )?;
        Ok(Self {
            fixtures,
            runs,
            runner,
            foreign,
            acquired,
            issued,
        })
    }

    fn run(&self) -> TurnRun<'_> {
        TurnRun {
            runner_id: &self.runner,
            run_id: &self.issued.run_id,
            fencing_token: self.acquired.fence.as_u64(),
        }
    }

    fn command(&self) -> TurnCheckpointCommand {
        TurnCheckpointCommand {
            fencing_token: self.acquired.fence.as_u64(),
            operation_id: CheckpointOperationId(afd_db::test_util::mint_id().as_str().to_owned()),
            action: TurnCheckpointAction::Begin(TurnCheckpointBegin {
                expected_head: None,
                parent: None,
                format_version: af_wire::run::TURN_CHECKPOINT_FORMAT,
                workspace: TurnWorkspace::ApiOnly,
                history_digest: "a".repeat(64),
                page_count: 0,
                new_bytes: 0,
                logical_bytes: 0,
                entry_count: 0,
            }),
        }
    }

    async fn begin(&self, input: TurnCheckpointCommand) -> Checked<TurnCheckpointPlan> {
        Ok(self
            .runs
            .begin_turn_checkpoint(self.run(), &valid(input)?, CheckpointCipher::default())
            .await?)
    }

    fn tasks(&self) -> afd_fleet::durable_task::DurableTasks {
        let turns = afd_turns::Turns::new(
            self.fixtures.database.clone(),
            self.fixtures.bus().clone(),
            af_crypto::entropy::Entropy::new(),
        );
        afd_fleet::durable_task::DurableTasks::new(
            self.runs.clone(),
            turns,
            afd_fleet::durable_task::DurableTaskDependencies::from(&self.fixtures.plane()),
        )
    }

    async fn counts(&self) -> Checked<(i64, i64, i64, Option<Uuid7>)> {
        let mut connection = self.fixtures.database.acquire().await?;
        Ok(sqlx::query_as(
            "SELECT
            (SELECT count(*) FROM runner.checkpoints WHERE turn_id=$1),
            (SELECT count(*) FROM loops.replay_receipts WHERE scope LIKE $2),
            (SELECT next_checkpoint_generation FROM runner.checkpoint_heads WHERE turn_id=$1),
            (SELECT head_checkpoint_id FROM runner.checkpoint_heads WHERE turn_id=$1)",
        )
        .bind(&self.acquired.turn_id)
        .bind(receipts_of(&self.acquired.turn_id))
        .fetch_one(&mut *connection)
        .await?)
    }
}

/// A `LIKE` pattern for the allocation receipts of `turn`, whatever its
/// workspace: `loops.replay_receipts` scopes them `<workspace>:turn:<turn>:checkpoint`.
/// The sandbox a fixture capture's files are taken in.
const fn sandbox() -> af_wire::durable_task::CheckpointSandbox {
    af_wire::durable_task::CheckpointSandbox {
        engine: af_wire::runner::SandboxEngine::Firecracker,
        guest_agent_digest: None,
    }
}

fn receipts_of(turn: &Uuid7) -> String {
    format!("%:turn:{turn}:checkpoint")
}

fn required<T>(value: Option<T>) -> Checked<T> {
    value.ok_or_else(|| std::io::Error::other("complete ordinary run fixture").into())
}

fn valid(input: TurnCheckpointCommand) -> Checked<garde::Valid<TurnCheckpointCommand>> {
    Ok(garde::Unvalidated::new(input).validate()?)
}

#[tokio::test]
async fn a_lost_begin_acknowledgement_reuses_the_exact_generation_and_pin() -> Checked {
    let case = Case::new().await?;
    let input = case.command();
    let first = case.begin(input.clone()).await?;
    let replay = case.begin(input).await?;
    assert_eq!(first.checkpoint_id, replay.checkpoint_id);
    assert_eq!(first.generation, 1);
    assert_eq!(replay.generation, 1);
    assert_eq!(first.pin.id, replay.pin.id);
    assert_eq!(first.pin.resource_version, replay.pin.resource_version);
    assert_eq!(first.pin.operation_deadline, replay.pin.operation_deadline);
    assert_eq!(first.pin.expires_at, replay.pin.expires_at);
    assert!(!first.replayed);
    assert!(replay.replayed);
    assert_eq!(first.scope.turn_id.0, case.acquired.turn_id.as_str());
    assert_eq!(first.scope.fleet_id.0, case.acquired.fleet_id.as_str());
    assert_eq!(
        first.scope.workspace_id.0,
        case.acquired.workspace_id.as_str()
    );
    assert_eq!(first.scope.workspace, TurnWorkspace::ApiOnly);
    assert_eq!(first.page_ids, Vec::<CheckpointOperationId>::new());
    assert!(first.pin.expires_at <= first.pin.operation_deadline);
    assert_eq!(case.counts().await?, (1, 1, 2, None));
    Ok(())
}

#[tokio::test]
async fn a_changed_begin_or_a_retired_plan_cannot_reallocate_its_operation() -> Checked {
    let case = Case::new().await?;
    let original = case.command();
    let saved = case.begin(original.clone()).await?;
    let mut changed = original.clone();
    if let TurnCheckpointAction::Begin(input) = &mut changed.action {
        input.history_digest = "b".repeat(64);
    }
    assert!(
        case.runs
            .begin_turn_checkpoint(case.run(), &valid(changed)?, CheckpointCipher::default())
            .await
            .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_CONFLICT)
    );
    assert_eq!(case.counts().await?, (1, 1, 2, None));
    let mut connection = case.fixtures.database.acquire().await?;
    sqlx::query("DELETE FROM runner.checkpoints WHERE id=$1 AND turn_id=$2")
        .bind(Uuid7::parse(&saved.checkpoint_id.0)?)
        .bind(&case.acquired.turn_id)
        .execute(&mut *connection)
        .await?;
    drop(connection);
    assert!(
        case.runs
            .begin_turn_checkpoint(case.run(), &valid(original)?, CheckpointCipher::default())
            .await
            .is_err_and(|fault| fault.code() == error_code::RUN_CHECKPOINT_CONFLICT)
    );
    assert_eq!(case.counts().await?, (0, 1, 2, None));
    Ok(())
}

#[tokio::test]
async fn a_foreign_runner_or_wrong_fence_allocates_no_checkpoint() -> Checked {
    let case = Case::new().await?;
    let input = valid(case.command())?;
    let foreign = TurnRun {
        runner_id: &case.foreign,
        ..case.run()
    };
    assert!(
        case.runs
            .begin_turn_checkpoint(foreign, &input, CheckpointCipher::default())
            .await
            .is_err_and(|fault| fault.code() == error_code::RUN_NOT_FOUND)
    );
    let mut input = case.command();
    input.fencing_token += 1;
    let wrong = TurnRun {
        fencing_token: input.fencing_token,
        ..case.run()
    };
    assert!(
        case.runs
            .begin_turn_checkpoint(wrong, &valid(input)?, CheckpointCipher::default())
            .await
            .is_err_and(|fault| fault.code() == error_code::RUN_STALE_FENCING_TOKEN)
    );
    let mut connection = case.fixtures.database.acquire().await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM runner.checkpoint_heads WHERE turn_id=$1")
            .bind(&case.acquired.turn_id)
            .fetch_one(&mut *connection)
            .await?;
    assert_eq!(count, 0);
    Ok(())
}

#[tokio::test]
async fn a_settled_source_cannot_begin_recovery() -> Checked {
    let case = Case::new().await?;
    let mut connection = case.fixtures.database.acquire().await?;
    sqlx::query(
        "WITH moved AS (DELETE FROM loops.active_turns WHERE id=$1 RETURNING *)
         INSERT INTO loops.done_turns
           (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
            settled_at, durable_task_id, durable_task_generation, durable_task_activity,
            durable_task_activity_sequence, opening_counted, created_at)
         SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
                producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
                resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
                clock_timestamp(), durable_task_id, durable_task_generation, durable_task_activity,
                durable_task_activity_sequence, (opened_at IS NOT NULL), created_at
         FROM moved",
    )
    .bind(&case.acquired.turn_id)
    .execute(&mut *connection)
    .await?;
    drop(connection);
    assert!(
        case.runs
            .begin_turn_checkpoint(
                case.run(),
                &valid(case.command())?,
                CheckpointCipher::default()
            )
            .await
            .is_err_and(|fault| fault.code() == error_code::RUN_LOST)
    );
    let mut connection = case.fixtures.database.acquire().await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM loops.replay_receipts WHERE scope LIKE $1")
            .bind(receipts_of(&case.acquired.turn_id))
            .fetch_one(&mut *connection)
            .await?;
    assert_eq!(count, 0);
    Ok(())
}

#[tokio::test]
async fn a_revoked_drained_or_degraded_host_cannot_allocate_a_checkpoint() -> Checked {
    use afd_api_wire::admin::AdminState;

    for state in [AdminState::Drained, AdminState::Revoked, AdminState::Active] {
        let case = Case::new().await?;
        let mut connection = case.fixtures.database.acquire().await?;
        sqlx::query("UPDATE runner.runners SET status=$2,degraded_reason=$3 WHERE id=$1")
            .bind(&case.runner)
            .bind(required(af_core::spelling::to_spelling(&state))?)
            .bind((state == AdminState::Active).then_some("failed self-test"))
            .execute(&mut *connection)
            .await?;
        drop(connection);
        assert!(
            case.runs
                .begin_turn_checkpoint(
                    case.run(),
                    &valid(case.command())?,
                    CheckpointCipher::default()
                )
                .await
                .is_err_and(|fault| fault.code() == error_code::RUN_LOST)
        );
        let mut connection = case.fixtures.database.acquire().await?;
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM runner.checkpoint_heads WHERE turn_id=$1")
                .bind(&case.acquired.turn_id)
                .fetch_one(&mut *connection)
                .await?;
        assert_eq!(count, 0);
    }
    Ok(())
}
