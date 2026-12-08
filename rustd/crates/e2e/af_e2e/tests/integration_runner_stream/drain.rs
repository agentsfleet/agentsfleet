//! Drain must answer an accepted native renewal before announcing the final connection close.
#![expect(clippy::expect_used, reason = "integration preconditions fail loudly")]

use af_core::timing::STREAM_ANSWER_TIMEOUT;
use af_stream::Transport;
use af_wire::protocol::StreamKind;
use agentsfleetd::serve::drain::DRAIN_TIMEOUT;
use agentsfleetd::supervisor::Supervisor;
use serde_json::json;
use sqlx::{Postgres, Transaction};

use super::raw::Native;
use crate::{
    e2e::{Scenario, scenario},
    wire,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn draining_sends_go_away_after_an_in_flight_native_renewal_answer() {
    for transport in [Transport::H2, Transport::H3] {
        let mut supervisor = Supervisor::new();
        let scene = scenario(&mut supervisor).await;
        let mut native = Native::connect(&scene, transport).await;
        native.heartbeat().await;
        native.ready().await;
        let assignment = native.expect(StreamKind::Work, "run").await;
        let (run, fence) =
            wire::run_and_fence(assignment.pointer("/run").expect("native response field"));
        // The usage report takes no host lock; it waits on its run row lock.
        let (host, blocker) = hold_thread(&scene, &run).await;
        native
            .send(
                StreamKind::Control,
                &json!({
                    "type":"usage_report",
                    "request_id":4,
                    "attempt_id":run,
                    "fencing_token":fence,
                    "seq":0,
                    "lines":[]
                }),
            )
            .await;
        wait_for_thread_wait(&scene, blocker).await;
        let drain = scene.booted.drain.clone();
        let settled = tokio::spawn(async move { drain.settle(DRAIN_TIMEOUT).await });
        scene.booted.drain.accepting().cancelled().await;
        host.commit()
            .await
            .expect("release accepted usage report during drain");
        let ack = native.expect(StreamKind::Control, "usage_ack").await;
        assert_eq!((*wire::pointer(&ack, "/request_id")), 4);
        assert_eq!((*wire::pointer(&ack, "/answer/status")), "ok");
        assert!(ack.pointer("/answer/response/recorded_through").is_none());
        let away = native.expect(StreamKind::Control, "go_away").await;
        assert_eq!(
            (*wire::pointer(&away, "/error_code")),
            serde_json::Value::Null
        );
        native.ended(STREAM_ANSWER_TIMEOUT).await;
        native.close().await;
        let drained = settled.await.expect("drain task joins");
        assert!(drained.is_clean(), "native drain: {drained:?}");
        supervisor.shutdown().await;
        scene.cleanup().await;
    }
}

async fn hold_thread(scene: &Scenario, run: &str) -> (Transaction<'static, Postgres>, i32) {
    let mut host = Transaction::begin(
        scene
            .booted
            .database
            .acquire()
            .await
            .expect("host connection"),
        None,
    )
    .await
    .expect("host transaction");
    let blocker = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *host)
        .await
        .expect("owned blocker identity");
    let run = af_core::id::Uuid7::parse(run).expect("the assignment names a run");
    let _held: af_core::id::Uuid7 =
        sqlx::query_scalar("SELECT id FROM exec.attempts WHERE id = $1 FOR UPDATE")
            .bind(&run)
            .fetch_one(&mut *host)
            .await
            .expect("hold the run row");
    (host, blocker)
}

async fn wait_for_thread_wait(scene: &Scenario, blocker: i32) {
    tokio::time::timeout(STREAM_ANSWER_TIMEOUT, async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(blocker)
            .fetch_one(
                &mut *scene
                    .booted
                    .database
                    .acquire()
                    .await
                    .expect("lock observer"),
            )
            .await
            .expect("observe this host's real wait");
            if waiting {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("renewal reaches the held thread lock");
}
