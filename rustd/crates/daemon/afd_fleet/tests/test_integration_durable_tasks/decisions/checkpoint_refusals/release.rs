//! A restore's reader pin releases once, idempotently, by the fence that owns
//! it, and authorizes nothing after.

use af_core::error_code;
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointMode, CheckpointPin, CheckpointPinInput, CheckpointTransferPurpose,
    DecisionDurableTaskVersion,
};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskRun, DurableTasks};

use super::{
    super::{
        super::fixture::{Case, exercise, id},
        checkpoint::{complete, input, valid},
        checkpoint_remote::configured,
        checkpoint_server::Server,
        fixture::Decisions,
    },
    connection,
    custody::authorization,
    planned, refused,
};

// Value: protects=a restore's reader pin is released by the run and fence that own it,
// a repeated release is the same success, and a released pin authorizes and renews
// nothing; fails_when=release skips the fence or owner check, refuses a pin already
// released, releases a writer's pin, or leaves the pin live; why_new=reader pins were
// never released and held their generation until expiry; seam=the production task verbs
// over live Postgres.
#[tokio::test]
async fn test_integration_restore_batches_auth_refreshes_urls_and_releases_pins() {
    exercise(release).await;
}

async fn release(case: &Case) {
    let server = Server::start().await;
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let tasks = configured(&fixture, &server).await;
    let request = input(
        &task,
        case,
        CheckpointMode::RetainBase,
        None,
        &"0".repeat(40),
    );
    let writing = planned(&tasks, case, request).await;
    let plan = complete(&tasks, case, &task, &writing).await;
    let checkpoint = id(&plan.checkpoint_id);
    let bootstrap = tasks
        .checkpoint_authorizations(
            case.run(),
            &checkpoint,
            &valid(authorization(
                case,
                &task,
                CheckpointTransferPurpose::Restore,
                None,
                vec![],
            )),
        )
        .await
        .expect("a ready base bootstraps a restore");
    let reader = id(&bootstrap.plan.pin.id);
    refusals(&tasks, case, &checkpoint, &writing.pin.id, &reader).await;
    for attempt in ["first", "repeated"] {
        let outcome = tasks
            .release_checkpoint_pin(case.run(), &checkpoint, &reader)
            .await;
        assert!(
            outcome.is_ok(),
            "the {attempt} release succeeds: {outcome:?}"
        );
        assert!(
            released(case, &reader).await,
            "the {attempt} release leaves it released"
        );
    }
    spent(&tasks, case, &task, &checkpoint, &bootstrap.plan.pin).await;
    fixture.model.finish().await.expect("fixture cleanup");
    server.finish().await;
}

/// A writer's pin, an unknown pin and a stale fence each release nothing.
async fn refusals(
    tasks: &DurableTasks,
    case: &Case,
    checkpoint: &Uuid7,
    writer: &str,
    reader: &Uuid7,
) {
    refused(
        tasks
            .release_checkpoint_pin(case.run(), checkpoint, &id(writer))
            .await,
        error_code::DURABLE_TASK_CHECKPOINT_INCOMPATIBLE,
        "a capture's writer pin is not a restore's to release",
    );
    refused(
        tasks
            .release_checkpoint_pin(case.run(), checkpoint, &mint_id())
            .await,
        error_code::DURABLE_TASK_NOT_FOUND,
        "a pin the checkpoint never issued is not found",
    );
    let stale = DurableTaskRun {
        fencing_token: case.run().fencing_token + 1,
        ..case.run()
    };
    refused(
        tasks
            .release_checkpoint_pin(stale, checkpoint, reader)
            .await,
        error_code::RUN_STALE_FENCING_TOKEN,
        "a fence that does not own the run releases nothing",
    );
    assert!(
        !released(case, reader).await,
        "a refused release leaves the pin live"
    );
}

/// A released pin renews nothing and authorizes no read.
async fn spent(
    tasks: &DurableTasks,
    case: &Case,
    task: &DecisionDurableTaskVersion,
    checkpoint: &Uuid7,
    pin: &CheckpointPin,
) {
    refused(
        tasks
            .renew_checkpoint_pin(
                case.run(),
                checkpoint,
                &id(&pin.id),
                &valid(CheckpointPinInput {
                    fencing_token: case.run().fencing_token,
                    durable_task: task.clone(),
                    resource_version: pin.resource_version,
                }),
            )
            .await,
        error_code::DURABLE_TASK_STALE_STATE,
        "a released pin renews nothing",
    );
    let read = tasks
        .checkpoint_authorizations(
            case.run(),
            checkpoint,
            &valid(authorization(
                case,
                task,
                CheckpointTransferPurpose::Restore,
                Some(pin.id.clone()),
                vec![mint_id().into()],
            )),
        )
        .await;
    assert!(read.is_err(), "a released pin authorizes no read");
}

/// Whether `pin`'s row records its release.
async fn released(case: &Case, pin: &Uuid7) -> bool {
    sqlx::query_scalar("SELECT released_at IS NOT NULL FROM runner.checkpoint_pins WHERE id = $1")
        .bind(pin)
        .fetch_one(&mut *connection(case).await)
        .await
        .expect("the pin row")
}
