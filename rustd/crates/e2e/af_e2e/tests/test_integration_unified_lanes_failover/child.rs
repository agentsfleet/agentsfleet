//! Runner 1 child process that holds a live native stream and is terminated via
//! real OS `SIGKILL` mid-run.

use std::io::Write as _;
use std::net::SocketAddr;
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt as _;
use std::process::Stdio;
use std::time::Duration;

use af_core::env::{ProcessEnv, optional};

use af_stream::Transport;
use af_wire::protocol::StreamKind;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::process::Command;

use crate::e2e::Scenario;
use crate::test_integration_runner_stream::raw::Native;
use crate::wire;

const ENV_ADDR: &str = "AF_E2E_SIGKILL_RUNNER_ADDR";
const ENV_TOKEN: &str = "AF_E2E_SIGKILL_RUNNER_TOKEN";
const ENV_CA: &str = "AF_E2E_SIGKILL_RUNNER_CA";
const READY_PREFIX: &str = "RUNNER1_READY ";
const CHILD_TIMEOUT: Duration = Duration::from_secs(15);

pub(super) const RUNNER1_CHUNK: &str = "runner-1 partial stream";

pub(super) struct KilledRun {
    pub(super) run_id: String,
    pub(super) fence: u64,
    pub(super) conn_id: String,
}

/// Separate OS child entry point invoked by the parent E2E test and killed via
/// `SIGKILL` while holding a live runner heartbeat and active attempt.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runner_one_sigkill_worker() {
    let Some(addr_text) = optional(&ProcessEnv, ENV_ADDR) else {
        return;
    };
    let token = optional(&ProcessEnv, ENV_TOKEN).expect("runner 1 token env");
    let ca_file = optional(&ProcessEnv, ENV_CA).expect("runner 1 ca env");
    let addr: SocketAddr = addr_text.parse().expect("runner 1 stream addr");
    let trust = af_stream::tls::Trust::with_roots(&*ca_file);
    let mut native = Native::connect_at_with_trust(addr, &token, Transport::H2, &trust).await;
    native.heartbeat().await;
    native.ready().await;
    let assignment = native.expect(StreamKind::Work, "run").await;
    let (run_id, fence) =
        wire::run_and_fence(assignment.pointer("/run").expect("assigned run payload"));
    send_usage_and_chunk(&mut native, &run_id, fence).await;
    let marker = json!({"run_id": run_id, "fence": fence, "conn_id": native.owner});
    let mut out = std::io::stdout().lock();
    writeln!(out, "{READY_PREFIX}{marker}").expect("write ready marker");
    out.flush().expect("flush ready marker");
    drop(out);
    // Hold socket and heartbeat open indefinitely until the parent sends SIGKILL.
    std::future::pending::<()>().await;
}

async fn send_usage_and_chunk(native: &mut Native, run_id: &str, fence: u64) {
    native
        .send(
            StreamKind::Control,
            &json!({
                "type": "usage_report",
                "request_id": 11,
                "attempt_id": run_id,
                "fencing_token": fence,
                "seq": 0,
                "lines": [{
                    "seq": 0,
                    "at": af_core::clock::now().to_string(),
                    "input_tokens": 5000,
                    "cached_input_tokens": 0,
                    "cache_write_tokens": 0,
                    "cache_write_5m_tokens": 0,
                    "cache_write_1h_tokens": 0,
                    "output_tokens": 1000
                }]
            }),
        )
        .await;
    let ack = native.expect(StreamKind::Control, "usage_ack").await;
    assert_eq!(*wire::pointer(&ack, "/answer/status"), "ok");
    native
        .send(
            StreamKind::Progress,
            &json!({
                "type": "progress",
                "run_id": run_id,
                "request": {
                    "frames": [{
                        "fleet_response_chunk": {
                            "text": RUNNER1_CHUNK,
                            "text_kind": "answer",
                            "stream_start": true,
                            "stream_contiguous": true,
                            "stream_seq": 0
                        }
                    }]
                }
            }),
        )
        .await;
}

/// Spawns Runner 1 in a real OS child process, waits for it to claim Attempt 1
/// and stream a live SSE chunk, then terminates it with real `SIGKILL`.
pub(super) async fn spawn_and_sigkill_runner_one(
    scene: &Scenario,
    sse: &mut super::verify::SseReader,
) -> KilledRun {
    let exe = std::env::current_exe().expect("current test binary path");
    let mut child = Command::new(exe)
        .arg("--exact")
        .arg("test_integration_unified_lanes_failover::child::runner_one_sigkill_worker")
        .arg("--nocapture")
        .env(ENV_ADDR, scene.booted.runner_stream_address.to_string())
        .env(ENV_TOKEN, &scene.token)
        .env(ENV_CA, agentsfleetd::test_util::runner_stream::root_file())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn runner 1 child process");
    let stdout = child.stdout.take().expect("child stdout");
    let killed = read_ready_marker(stdout).await;
    sse.wait_for_text(RUNNER1_CHUNK).await;
    child.kill().await.expect("send real SIGKILL to runner 1");
    let status = child.wait().await.expect("reap SIGKILLed runner 1");
    #[cfg(unix)]
    assert_eq!(
        status.signal(),
        Some(9),
        "runner 1 must exit via OS SIGKILL (signal 9), got {status:?}"
    );
    killed
}

async fn read_ready_marker(stdout: tokio::process::ChildStdout) -> KilledRun {
    let mut lines = BufReader::new(stdout).lines();
    tokio::time::timeout(CHILD_TIMEOUT, async {
        while let Some(line) = lines.next_line().await.expect("read child stdout") {
            if let Some(payload) = line.strip_prefix(READY_PREFIX) {
                let parsed: Value = serde_json::from_str(payload).expect("marker json");
                return KilledRun {
                    run_id: parsed
                        .get("run_id")
                        .and_then(Value::as_str)
                        .expect("run_id")
                        .to_owned(),
                    fence: parsed.get("fence").and_then(Value::as_u64).expect("fence"),
                    conn_id: parsed
                        .get("conn_id")
                        .and_then(Value::as_str)
                        .expect("conn_id")
                        .to_owned(),
                };
            }
        }
        panic!("runner 1 child exited before publishing ready marker");
    })
    .await
    .expect("runner 1 child ready marker within timeout")
}
