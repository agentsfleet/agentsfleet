//! An archive reaches a different daemon, and a lost command cannot preserve renewal authority.

use super::{TestResult, faults, fixture::Fixture, signals};
use crate::wire;
use af_core::{clock, id::Uuid7};
use af_stream::Transport;
use af_wire::protocol::StreamKind;
use afd_bus::Subject;
use serde_json::json;
use std::sync::atomic::Ordering;

// Value: protects=an archive commits cancellation and reaches the owning replica's native stream;
// fails_when=the operator mutation omits the marker/push or settlement loses the refusal class;
// why_new=the setup store's publisher test has no gateway or native consumer;
// seam=two production daemons, authenticated HTTP, real Bus and Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_archive_on_another_replica_cancels_and_settles_the_native_run() -> TestResult {
    for transport in [Transport::H2, Transport::H3] {
        let fixture = Fixture::start().await?;
        let mut native = fixture.native(transport).await;
        native.heartbeat().await;
        native.ready().await;
        let held = signals::assign(&mut native).await?;
        assert_eq!(held.event, fixture.scene.turn_id);
        fixture.operator.archive(&fixture.scene).await?;
        signals::cancelled(&mut native, &held).await?;
        assert_marked(&fixture, &held).await?;
        signals::report(&fixture.scene, &mut native, &held, true).await?;
        native.close().await;
        fixture.finish().await?;
    }
    Ok(())
}

// Value: protects=a lost cancel ends only its marked run at the next native batch;
// fails_when=cancel authority depends on publication or the sibling loses its deadline;
// why_new=single-run refusal tests cannot show independent sibling renewal;
// seam=real creator mutation and Postgres, with only its runner command dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_cancel_refuses_its_run_and_renews_its_sibling_in_one_batch() -> TestResult {
    for transport in [Transport::H2, Transport::H3] {
        let mut fixture = Fixture::start().await?;
        let (_, sibling) = fixture.sibling("Pull request review").await;
        let mut native = fixture.native(transport).await;
        let held = pair(&fixture, &mut native).await?;
        let [cancelled, live] = &held;
        assert_eq!(cancelled.event, fixture.scene.turn_id);
        assert_eq!(live.event, sibling);
        lost_archive(&fixture).await?;
        assert_marked(&fixture, cancelled).await?;
        let heartbeat_ack = signals::heartbeat(&mut native, &[cancelled, live], 4).await;
        let cancelled_ack = signals::renew(&mut native, cancelled, 5).await;
        let live_ack = signals::renew(&mut native, live, 6).await;
        assert_mixed(&heartbeat_ack, &cancelled_ack, &live_ack, cancelled)?;
        signals::report(&fixture.scene, &mut native, cancelled, true).await?;
        signals::report(&fixture.scene, &mut native, live, false).await?;
        native.close().await;
        fixture.finish().await?;
    }
    Ok(())
}

async fn pair(
    fixture: &Fixture,
    native: &mut super::super::raw::Native,
) -> TestResult<[signals::Held; 2]> {
    native.heartbeat().await;
    native
        .send(
            StreamKind::Control,
            &json!({"type":"ready","credits":2,
        "revision":1,"observed_assignments":0}),
        )
        .await;
    let mut held = [
        signals::assign(native).await?,
        signals::assign(native).await?,
    ];
    held.sort_by_key(|run| run.event != fixture.scene.turn_id);
    Ok(held)
}

async fn lost_archive(fixture: &Fixture) -> TestResult {
    let (bus, dropped) = faults::dropping(
        fixture.bus.clone(),
        Subject::RunnerCommand(fixture.scene.runner_id.clone()),
    );
    let creations = fixture.creations(bus);
    let access = fixture.operator.access(&fixture.scene);
    let current = creations.read(access, &fixture.scene.fleet).await?;
    let archive: afd_api_wire::fleet::PatchFleetRequest =
        serde_json::from_value(json!({"status": "archived"}))?;
    let archive = garde::Unvalidated::new(archive).validate()?;
    creations
        .patch(access, &fixture.scene.fleet, Some(&current.etag), &archive)
        .await?;
    assert_eq!(
        dropped.load(Ordering::SeqCst),
        1,
        "the real archive publication was lost"
    );
    Ok(())
}

async fn assert_marked(fixture: &Fixture, held: &signals::Held) -> TestResult {
    let marked: bool =
        sqlx::query_scalar("SELECT cancel_requested_at IS NOT NULL FROM loops.runs WHERE id=$1")
            .bind(Uuid7::parse(&held.run)?)
            .fetch_one(&mut *fixture.scene.booted.database.acquire().await?)
            .await?;
    assert!(
        marked,
        "native cancellation must have a committed database marker"
    );
    Ok(())
}

fn assert_mixed(
    heartbeat_ack: &serde_json::Value,
    cancelled_ack: &serde_json::Value,
    live_ack: &serde_json::Value,
    cancelled: &signals::Held,
) -> TestResult {
    assert_eq!(wire::pointer(heartbeat_ack, "/answer/status"), "ok");
    let expires: jiff::Timestamp =
        wire::pointer(heartbeat_ack, "/answer/response/heartbeat_expires_at")
            .as_str()
            .ok_or("host heartbeat deadline missing")?
            .parse()?;
    assert!(
        expires > clock::now(),
        "the host heartbeat deadline advances for live work"
    );
    let cancel_attempts = wire::pointer(heartbeat_ack, "/answer/response/cancel_attempts")
        .as_array()
        .ok_or("cancel_attempts missing")?;
    assert_eq!(cancel_attempts, &[json!(cancelled.run)]);
    assert_eq!(
        wire::pointer(cancelled_ack, "/answer/error_code"),
        af_core::error_code::RUN_CANCELLED.as_str()
    );
    assert_eq!(wire::pointer(cancelled_ack, "/answer/retryable"), false);
    assert_eq!(wire::pointer(live_ack, "/answer/status"), "ok");
    Ok(())
}
