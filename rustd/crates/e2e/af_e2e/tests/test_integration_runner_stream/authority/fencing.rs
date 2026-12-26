//! Stale native issue and renewal operations cannot regain authority after a host-lock wait.

use super::super::raw::Native;
use super::{
    TestResult,
    fixture::Fixture,
    locks::{self, HostLock, Replacement},
    signals,
};
use crate::wire;
use af_stream::Transport;
use af_wire::protocol::StreamKind;
use serde_json::json;

// Value: protects=the host lock rechecks credential and connection after waiting;
// fails_when=an old native assignment issues work or an old renewal advances expiry;
// why_new=capacity-store tests bypass the native gateway and assignment owner;
// seam=real daemons and Postgres locks; direct row replacement models lost notifications.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale_native_grants_cannot_survive_rotation_or_supersession_at_the_host_lock() -> TestResult
{
    for transport in [Transport::H2, Transport::H3] {
        for replacement in [Replacement::Rotate, Replacement::Supersede] {
            let fixture = Fixture::start().await?;
            stale_assignment(&fixture, transport, replacement).await?;
            fixture.finish().await?;
            let fixture = Fixture::start().await?;
            stale_renewal(&fixture, transport, replacement).await?;
            fixture.finish().await?;
        }
    }
    Ok(())
}

async fn stale_assignment(
    fixture: &Fixture,
    transport: Transport,
    replacement: Replacement,
) -> TestResult {
    let mut old = fixture.native(transport).await;
    old.heartbeat().await;
    let locked = HostLock::hold(&fixture.scene).await?;
    old.ready().await;
    let waiter = locked.blocked(&fixture.scene).await?;
    let token = locked.replace(&fixture.scene, replacement).await?;
    locks::finished(&fixture.scene, waiter).await?;
    assert_unissued(fixture, replacement).await?;
    let mut current =
        Native::connect_at(fixture.peer.runner_stream_address, &token, transport).await;
    current.heartbeat().await;
    signals::no_assignment(&mut old).await?;
    current.ready().await;
    let held = signals::assign(&mut current).await?;
    assert_eq!(held.event, fixture.scene.turn_id);
    signals::report(&fixture.scene, &mut current, &held, false).await?;
    current.close().await;
    old.close().await;
    Ok(())
}

async fn assert_unissued(fixture: &Fixture, replacement: Replacement) -> TestResult {
    let issued: i64 = sqlx::query_scalar("SELECT count(*) FROM loops.runs WHERE turn_id=$1")
        .bind(&fixture.scene.turn_id)
        .fetch_one(&mut *fixture.scene.booted.database.acquire().await?)
        .await?;
    assert_eq!(issued, 0, "a stale issue wrote a run: {replacement:?}");
    let pending: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM loops.active_turns WHERE id=$1)")
            .bind(&fixture.scene.turn_id)
            .fetch_one(&mut *fixture.scene.booted.database.acquire().await?)
            .await?;
    assert!(pending, "refused issuance must retain the admitted work");
    Ok(())
}

async fn stale_renewal(
    fixture: &Fixture,
    transport: Transport,
    replacement: Replacement,
) -> TestResult {
    let mut old = fixture.native(transport).await;
    old.heartbeat().await;
    old.ready().await;
    let held = signals::assign(&mut old).await?;
    let before_beat: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT heartbeat_expires_at FROM runner.connections WHERE id = $1")
            .bind(af_core::id::Uuid7::parse(&old.owner)?)
            .fetch_one(&mut *fixture.scene.booted.database.acquire().await?)
            .await?;
    let locked = HostLock::hold(&fixture.scene).await?;
    old.send(
        StreamKind::Control,
        &json!({
            "type":"heartbeat",
            "request_id":4,
            "connection_id":old.owner,
            "host_facts":wire::capable_beat(),
            "active_attempts":[held.run],
            "parked":[],
            "closing":false
        }),
    )
    .await;
    locked.blocked(&fixture.scene).await?;
    let token = locked.replace(&fixture.scene, replacement).await?;
    assert_stale_renewal(fixture, &mut old, before_beat.to_jiff()).await?;
    let run_uuid = af_core::id::Uuid7::parse(&held.run)?;
    if matches!(replacement, Replacement::Rotate) {
        let mut current = Native::connect_resuming(
            fixture.peer.runner_stream_address,
            &token,
            transport,
            &[run_uuid],
            &old.owner,
        )
        .await;
        let ack = signals::renew(&mut current, &held, 4).await;
        assert_eq!(wire::pointer(&ack, "/answer/status"), "ok");
        signals::report(&fixture.scene, &mut current, &held, false).await?;
        current.close().await;
    }
    old.close().await;
    Ok(())
}

async fn assert_stale_renewal(
    fixture: &Fixture,
    old: &mut Native,
    before_beat: jiff::Timestamp,
) -> TestResult {
    let denied = old.expect(StreamKind::Control, "heartbeat_ack").await;
    assert_eq!(wire::pointer(&denied, "/answer/status"), "refused");
    let after_beat: jiff_sqlx::Timestamp =
        sqlx::query_scalar("SELECT heartbeat_expires_at FROM runner.connections WHERE id = $1")
            .bind(af_core::id::Uuid7::parse(&old.owner)?)
            .fetch_one(&mut *fixture.scene.booted.database.acquire().await?)
            .await?;
    assert_eq!(
        after_beat.to_jiff(),
        before_beat,
        "a stale heartbeat advanced authority"
    );
    Ok(())
}
