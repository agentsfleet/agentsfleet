//! Statement, transaction, pool-checkout, and atomic state proofs for
//! autocommit upload reservation (`Uploads::reserve_row`) and folded artifact
//! probe / interrupt (`Uploads::transfer`).
#![expect(
    clippy::expect_used,
    reason = "integration suite fails loudly on unmet preconditions"
)]

use af_core::{error_code, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::artifact::{Action, Manifest, Progress, State, Transfer};
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;
use afd_db::test_util::statements::{self, Window, transactions_begun};
use afd_fleet::upload::Uploads;
use bytes::Bytes;

use super::fixture::{Fixture, pdf_bytes};
use crate::report_seed::{Held, held_in};
use crate::support::Fixtures;
use crate::test_integration_report_memory::report;

fn transfer(fence: u64, slot: u64, action: Action) -> Transfer {
    Transfer {
        fencing_token: fence,
        slot,
        action,
    }
}

async fn measure_transfer(
    uploads: &Uploads,
    db: &afd_db::Db,
    owner: &afd_db::Db,
    runner: &Uuid7,
    run_id: &Uuid7,
    input: Transfer,
) -> (afd_fleet::Result<Progress>, u64, u64, u64) {
    let acq_before = db.acquires();
    let tx_before = transactions_begun(owner).await;
    let window = Window::open(owner).await;
    let result = uploads.transfer(runner, run_id, input, Bytes::new()).await;
    let ran = window.close().await;
    let acquires = db.acquires() - acq_before;
    let tx = transactions_begun(owner).await - tx_before;
    (result, ran.total(), acquires, tx)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_upload_reserve_row_autocommits_and_handles_replay_and_fk_atomicity() {
    let fx = Fixture::start().await;
    let owner = fx.owner_with_stats().await;

    // Fresh store_part: 1 SQL in reserve_row (autocommit) + 1 vault credential read for R2 PUT
    // + 1 SQL in mark_stored = 3 SQL, 0 explicit tx (5 -> 3 wire RTs), 3 acquires.
    let op = mint_id();
    let body = pdf_bytes(128);
    let acq_before = fx.db.acquires();
    let tx_before = transactions_begun(&owner).await;
    let window = Window::open(&owner).await;
    let stored = fx
        .uploads
        .store_part(fx.input(&op, 0, Some("report.pdf"), body.clone()))
        .await
        .expect("fresh upload stores");
    let fresh_ran = window.close().await;
    assert_eq!(fresh_ran.total(), 3, "{:?}", fresh_ran.statements());
    assert_eq!(
        fresh_ran.calls_containing("INSERT INTO fleet.uploads"),
        1,
        "{:?}",
        fresh_ran.statements()
    );
    assert_eq!(transactions_begun(&owner).await - tx_before, 0);
    assert_eq!(fx.db.acquires() - acq_before, 3);

    // Replayed store_part: 3 SQL (reserve ON CONFLICT DO NOTHING + replay receipt + list_by_ids), 0 tx, 1 acquire.
    let acq_before = fx.db.acquires();
    let tx_before = transactions_begun(&owner).await;
    let window = Window::open(&owner).await;
    let replayed = fx
        .uploads
        .store_part(fx.input(&op, 0, Some("report.pdf"), body))
        .await
        .expect("replay succeeds");
    let replay_ran = window.close().await;
    assert_eq!(replayed.id, stored.id);
    assert_eq!(replay_ran.total(), 3, "{:?}", replay_ran.statements());
    assert_eq!(transactions_begun(&owner).await - tx_before, 0);
    assert_eq!(fx.db.acquires() - acq_before, 1);

    // Missing fleet FK violation: 0 explicit tx, 1 acquire; the single aborted autocommit statement
    // rolls back loops.replay_receipts atomically (pg_stat_statements omits aborted statements).
    let missing_op = mint_id();
    let mut missing = fx.input(&missing_op, 0, Some("missing.pdf"), pdf_bytes(64));
    missing.fleet_id = mint_id();
    let acq_before = fx.db.acquires();
    let tx_before = transactions_begun(&owner).await;
    let window = Window::open(&owner).await;
    let err = fx
        .uploads
        .store_part(missing)
        .await
        .expect_err("missing fleet refuses");
    let fk_ran = window.close().await;
    assert_eq!(err.code(), error_code::AGENTSFLEET_NOT_FOUND);
    assert_eq!(fk_ran.total(), 0, "{:?}", fk_ran.statements());
    assert_eq!(transactions_begun(&owner).await - tx_before, 0);
    assert_eq!(fx.db.acquires() - acq_before, 1);
    let receipt_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM loops.replay_receipts WHERE operation_id = $1")
            .bind(&missing_op)
            .fetch_one(&mut *fx.db.acquire().await.expect("db"))
            .await
            .expect("count receipts");
    assert_eq!(receipt_count, 0, "FK failure must roll back replay receipt");

    // reserve_row + R2 credential read (when bucket PUT fails before mark_stored):
    // 1 SQL in reserve_row + 1 vault credential read = 2 SQL, 0 explicit tx (reserve_row: 3 -> 1 wire RT), 2 acquires.
    fx.server.as_ref().expect("server").refuse_all_puts();
    let acq_before = fx.db.acquires();
    let tx_before = transactions_begun(&owner).await;
    let window = Window::open(&owner).await;
    let put_err = fx
        .uploads
        .store_part(fx.input(&mint_id(), 0, Some("fail.pdf"), pdf_bytes(64)))
        .await
        .expect_err("bucket put fails");
    let reserve_only_ran = window.close().await;
    assert_eq!(put_err.code(), error_code::UPLOAD_STORAGE_UNAVAILABLE);
    assert_eq!(
        reserve_only_ran.total(),
        2,
        "{:?}",
        reserve_only_ran.statements()
    );
    assert_eq!(
        reserve_only_ran.calls_containing("INSERT INTO fleet.uploads"),
        1,
        "{:?}",
        reserve_only_ran.statements()
    );
    assert_eq!(transactions_begun(&owner).await - tx_before, 0);
    assert_eq!(fx.db.acquires() - acq_before, 2);

    owner.close().await;
    fx.finish().await;
}

async fn settle_with_artifact(held: &Held) -> Manifest {
    let manifest = Manifest {
        slot: 0,
        call_number: 1,
        reference: "/workspace/report.pdf".to_owned(),
        size_bytes: 64,
        sha256: "a".repeat(64),
    };
    Uploads::reserve_report(
        &held.fixtures.database,
        &Entropy::new(),
        &held.runner,
        &held.issued.run_id,
        held.fence.as_u64(),
        std::slice::from_ref(&manifest),
    )
    .await
    .expect("reserve artifact");
    let body = report(held, held.fence.as_u64(), Vec::new());
    held.fixtures
        .plane()
        .report_with(
            &held.runner,
            &body,
            held.now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("settle run");
    manifest
}

async fn assert_non_uploading_interrupt_states(uploads: &Uploads, held: &Held, owner: &afd_db::Db) {
    let db = &held.fixtures.database;
    let run_id = &held.issued.run_id;
    let fence = held.fence.as_u64();

    // Expired artifact: interrupt is a 1-SQL no-op leaving interrupted_at NULL.
    sqlx::query(
        "UPDATE fleet.artifacts SET interrupted_at = NULL, \
         expires_at = clock_timestamp() - interval '1 minute' WHERE run_id = $1 AND slot = 0",
    )
    .bind(run_id)
    .execute(&mut *db.acquire().await.expect("db"))
    .await
    .expect("expire artifact");
    let (res, sql, acq, tx) = measure_transfer(
        uploads,
        db,
        owner,
        &held.runner,
        run_id,
        transfer(fence, 0, Action::Interrupt),
    )
    .await;
    assert_eq!((sql, acq, tx), (1, 1, 0));
    assert_eq!(res.expect("expired interrupt").state, State::Expired);
    let interrupted_at_null: bool = sqlx::query_scalar(
        "SELECT interrupted_at IS NULL FROM fleet.artifacts WHERE run_id = $1 AND slot = 0",
    )
    .bind(run_id)
    .fetch_one(&mut *db.acquire().await.expect("db"))
    .await
    .expect("check interrupted_at");
    assert!(interrupted_at_null);

    // Cancelled artifact: interrupt is a 1-SQL no-op leaving interrupted_at NULL.
    sqlx::query(
        "UPDATE fleet.artifacts SET cancelled_at = now(), \
         expires_at = clock_timestamp() + interval '1 hour' WHERE run_id = $1 AND slot = 0",
    )
    .bind(run_id)
    .execute(&mut *db.acquire().await.expect("db"))
    .await
    .expect("cancel artifact");
    let (res, sql, acq, tx) = measure_transfer(
        uploads,
        db,
        owner,
        &held.runner,
        run_id,
        transfer(fence, 0, Action::Interrupt),
    )
    .await;
    assert_eq!((sql, acq, tx), (1, 1, 0));
    assert_eq!(res.expect("cancelled interrupt").state, State::Cancelled);

    // Ready artifact: interrupt is a 1-SQL no-op leaving interrupted_at NULL.
    sqlx::query(
        "UPDATE fleet.artifacts SET cancelled_at = NULL, stored_at = now() \
          WHERE run_id = $1 AND slot = 0",
    )
    .bind(run_id)
    .execute(&mut *db.acquire().await.expect("db"))
    .await
    .expect("mark artifact ready");
    let (res, sql, acq, tx) = measure_transfer(
        uploads,
        db,
        owner,
        &held.runner,
        run_id,
        transfer(fence, 0, Action::Interrupt),
    )
    .await;
    assert_eq!((sql, acq, tx), (1, 1, 0));
    assert_eq!(res.expect("ready interrupt").state, State::Ready);
}

async fn assert_preparing_probe_and_interrupt(uploads: &Uploads, held: &Held, owner: &afd_db::Db) {
    let db = &held.fixtures.database;
    let run_id = &held.issued.run_id;
    let fence = held.fence.as_u64();

    // Unsettled run: Probe -> Preparing in 1 SQL / 1 acquire; Interrupt -> stale_fence in 1 SQL / 1 acquire.
    let (res, sql, acq, tx) = measure_transfer(
        uploads,
        db,
        owner,
        &held.runner,
        run_id,
        transfer(fence, 0, Action::Probe),
    )
    .await;
    assert_eq!((sql, acq, tx), (1, 1, 0));
    assert_eq!(
        res.expect("preparing probe"),
        Progress {
            received_bytes: 0,
            state: State::Preparing,
        }
    );

    let (res, sql, acq, tx) = measure_transfer(
        uploads,
        db,
        owner,
        &held.runner,
        run_id,
        transfer(fence, 0, Action::Interrupt),
    )
    .await;
    assert_eq!((sql, acq, tx), (1, 1, 0));
    assert_eq!(
        res.expect_err("unsettled interrupt refuses").code(),
        error_code::RUN_STALE_FENCING_TOKEN
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_artifact_probe_and_interrupt_fold_to_one_query_and_one_acquire() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let held = held_in(fixtures).await;
    let db = &held.fixtures.database;
    let uploads = Uploads::new(db.clone(), None, Entropy::new());
    let run_id = &held.issued.run_id;
    let fence = held.fence.as_u64();

    assert_preparing_probe_and_interrupt(&uploads, &held, &owner).await;
    let _manifest = settle_with_artifact(&held).await;

    // Settled uploading artifact: Probe -> Uploading in 1 SQL / 1 acquire (2 -> 1 RT, 2 -> 1 acquire).
    let (res, sql, acq, tx) = measure_transfer(
        &uploads,
        db,
        &owner,
        &held.runner,
        run_id,
        transfer(fence, 0, Action::Probe),
    )
    .await;
    assert_eq!((sql, acq, tx), (1, 1, 0));
    assert_eq!(
        res.expect("uploading probe"),
        Progress {
            received_bytes: 0,
            state: State::Uploading,
        }
    );

    // Wrong slot / wrong fence on Probe and Interrupt refuse with stale_fence in 1 SQL / 1 acquire.
    let (bad_probe, sql, acq, _) = measure_transfer(
        &uploads,
        db,
        &owner,
        &held.runner,
        run_id,
        transfer(fence, 9, Action::Probe),
    )
    .await;
    assert_eq!((sql, acq), (1, 1));
    assert_eq!(
        bad_probe.expect_err("wrong slot probe").code(),
        error_code::RUN_STALE_FENCING_TOKEN
    );

    // Interrupt on Uploading: 1 atomic CTE SQL / 1 acquire (2 -> 1 RT, 2 -> 1 acquire).
    let (res, sql, acq, tx) = measure_transfer(
        &uploads,
        db,
        &owner,
        &held.runner,
        run_id,
        transfer(fence, 0, Action::Interrupt),
    )
    .await;
    assert_eq!((sql, acq, tx), (1, 1, 0));
    assert_eq!(
        res.expect("uploading interrupt"),
        Progress {
            received_bytes: 0,
            state: State::Interrupted,
        }
    );

    // Probe and Append on Interrupted both observe Interrupted cleanly.
    let (probed, sql, acq, _) = measure_transfer(
        &uploads,
        db,
        &owner,
        &held.runner,
        run_id,
        transfer(fence, 0, Action::Probe),
    )
    .await;
    assert_eq!((sql, acq), (1, 1));
    assert_eq!(probed.expect("interrupted probe").state, State::Interrupted);

    let (append_noop, sql, acq, _) = measure_transfer(
        &uploads,
        db,
        &owner,
        &held.runner,
        run_id,
        transfer(fence, 0, Action::Append(0)),
    )
    .await;
    assert_eq!((sql, acq), (1, 1));
    assert_eq!(
        append_noop.expect("interrupted append noop").state,
        State::Interrupted
    );

    assert_non_uploading_interrupt_states(&uploads, &held, &owner).await;

    owner.close().await;
    held.fixtures.cleanup().await;
}
