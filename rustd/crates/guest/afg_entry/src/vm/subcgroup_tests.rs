//! Per-process sub-cgroup isolation and `cgroup.kill` teardown proof on Linux.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the guest"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_cgroup::{CGROUP_ROOT, PROC_PREFIX, SUBTREE_CONTROL, SubCgroup, TENANT_LEAF};
use af_guest_wire::GUEST_USER;
use af_guest_wire::protocol::{
    KillParams, METHOD_KILL, METHOD_LIST_PROCESSES, METHOD_PROCESS_STATUS, METHOD_RECOVERY_IDLE,
    METHOD_SPAWN, NOTIFY_EXITED, ProcessListParams, ProcessListResult, ProcessState,
    ProcessStatusParams, ProcessStatusResult, RecoveryParams, RecoveryProof, SpawnParams,
    SpawnResult, request,
};
use rustix::fs::{Gid, Uid};
use rustix::process::{Pid, test_kill_process};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::UnixStream;

use super::{leaf, tenant};
use crate::confine::FilesAs;

const PATIENCE: Duration = Duration::from_secs(10);

struct CleanupDir(PathBuf);

impl Drop for CleanupDir {
    fn drop(&mut self) {
        let _ignored = fs::remove_dir(&self.0);
    }
}

/// Minimal JSON-RPC host end over a `UnixStream`, keeping guest tests free of
/// runner crates.
struct TestHost {
    link: BufReader<UnixStream>,
    calls: u64,
}

impl TestHost {
    fn over(link: UnixStream) -> Self {
        Self {
            link: BufReader::new(link),
            calls: 0,
        }
    }

    async fn call<T: DeserializeOwned>(
        &mut self,
        method: &str,
        params: &(impl Serialize + Sync),
    ) -> T {
        self.calls += 1;
        let id = self.calls;
        let line = request(id, method, params).unwrap();
        self.link.get_mut().write_all(&line).await.unwrap();
        loop {
            let mut raw = String::new();
            let read = self.link.read_line(&mut raw).await.unwrap();
            assert!(read > 0, "guest link closed before answering {method}");
            let msg: serde_json::Value = serde_json::from_str(&raw).unwrap();
            if msg.get("id").and_then(serde_json::Value::as_u64) == Some(id) {
                let result = msg.get("result").cloned();
                assert!(result.is_some(), "{method} failed: {msg}");
                return serde_json::from_value(result.unwrap()).unwrap();
            }
        }
    }

    async fn wait_exited(&mut self, process_id: u64) {
        tokio::time::timeout(PATIENCE, async {
            loop {
                let mut raw = String::new();
                let read = self.link.read_line(&mut raw).await.unwrap();
                assert!(
                    read > 0,
                    "guest link closed before process {process_id} exited"
                );
                let msg: serde_json::Value = serde_json::from_str(&raw).unwrap();
                if msg.get("method").and_then(serde_json::Value::as_str) == Some(NOTIFY_EXITED)
                    && msg
                        .get("params")
                        .and_then(|params| params.get("process_id"))
                        .and_then(serde_json::Value::as_u64)
                        == Some(process_id)
                {
                    return;
                }
            }
        })
        .await
        .unwrap();
    }
}

/// Spawns `setsid sleep 300` inside a per-process sub-cgroup as `fsuid=1000`,
/// kills it via `process/kill`, and proves the sub-cgroup drains to `populated 0`,
/// removes `proc-<id>`, kills the detached grandchild PID, and lets
/// `recovery_idle` (`Quiescence::Quiet`) return `true`.
#[test]
fn test_sub_cgroup_kill_eliminates_setsid_orphans_and_allows_quiesce() {
    if !rustix::process::geteuid().is_root() {
        let probe = format!("afg-unpriv-probe-{}", std::process::id());
        let refused = SubCgroup::create(Path::new(CGROUP_ROOT), &probe);
        assert!(
            refused.is_err(),
            "non-root must not be able to create cgroups under {CGROUP_ROOT}"
        );
        return;
    }

    let cgroup_root = Path::new(CGROUP_ROOT);
    let suite_dir = cgroup_root.join(format!("afg-subcgroup-test-{}", std::process::id()));
    let _stale_cleanup = fs::remove_dir(&suite_dir);
    fs::create_dir(&suite_dir).unwrap();
    let _guard_suite = CleanupDir(suite_dir.clone());
    fs::write(suite_dir.join(SUBTREE_CONTROL), "+memory +pids").unwrap();
    let tenant_dir = leaf(&suite_dir, 128).unwrap();
    let _guard_tenant = CleanupDir(tenant_dir.clone());
    assert!(tenant_dir.ends_with(TENANT_LEAF));

    let tenant = Arc::new(tenant(&tenant_dir).unwrap());
    let workspace = tempfile::tempdir().unwrap();
    let pid_file = workspace.path().join("orphan.pid");
    let script = format!(
        "setsid sleep 300 </dev/null >/dev/null 2>&1 & echo $! > {} ; sleep 300",
        pid_file.display()
    );

    let (uid, gid) = GUEST_USER;
    let user = (Uid::from_raw(uid), Gid::from_raw(gid));

    // Run inside a dedicated thread with `fsuid=1000` (matching live guest agent).
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                FilesAs::user_for_test(user).unwrap();
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async {
                    run_orphan_kill_proof(
                        &tenant,
                        &tenant_dir,
                        workspace.path(),
                        &pid_file,
                        &script,
                    )
                    .await;
                });
                FilesAs::root(user, || Ok::<(), io::Error>(())).unwrap();
            })
            .join()
            .unwrap();
    });
}

async fn spawn_and_await_orphan(host: &mut TestHost, pid_file: &Path, script: &str) -> (u64, Pid) {
    let spawned: SpawnResult = host
        .call(
            METHOD_SPAWN,
            &SpawnParams {
                argv: Cow::Owned(vec![
                    "/bin/sh".to_owned(),
                    "-c".to_owned(),
                    script.to_owned(),
                ]),
                cwd: None,
                env: Cow::Owned(BTreeMap::new()),
                pty: false,
                daemon: false,
                timeout_ms: None,
            },
        )
        .await;
    tokio::time::timeout(PATIENCE, async {
        while !pid_file.exists()
            || fs::read_to_string(pid_file)
                .unwrap_or_default()
                .trim()
                .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let orphan_raw: i32 = fs::read_to_string(pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let orphan_pid = Pid::from_raw(orphan_raw).unwrap();
    assert!(
        test_kill_process(orphan_pid).is_ok(),
        "setsid grandchild must be alive before kill"
    );
    (spawned.process_id, orphan_pid)
}

async fn assert_orphan_active(host: &mut TestHost, tenant_dir: &Path, process_id: u64) -> PathBuf {
    let listed: ProcessListResult = host
        .call(METHOD_LIST_PROCESSES, &ProcessListParams {})
        .await;
    assert!(listed.processes.iter().any(|p| {
        p.process_id == process_id
            && p.status == ProcessState::Running
            && p.cgroup.as_deref() == Some(&format!("{PROC_PREFIX}{process_id}"))
    }));
    let idle_before: bool = host
        .call(
            METHOD_RECOVERY_IDLE,
            &RecoveryParams {
                proof: RecoveryProof::FileJobs,
            },
        )
        .await;
    assert!(
        !idle_before,
        "tenant leaf must report busy while sub-cgroup is populated"
    );
    let proc_dir = tenant_dir.join(format!("{PROC_PREFIX}{process_id}"));
    assert!(proc_dir.is_dir(), "per-process sub-cgroup dir must exist");
    proc_dir
}

async fn assert_orphan_killed_and_quiescent(
    host: &mut TestHost,
    proc_dir: &Path,
    process_id: u64,
    orphan_pid: Pid,
) {
    let _: serde_json::Value = host.call(METHOD_KILL, &KillParams { process_id }).await;
    host.wait_exited(process_id).await;
    let status: ProcessStatusResult = host
        .call(METHOD_PROCESS_STATUS, &ProcessStatusParams { process_id })
        .await;
    assert_eq!(status.status, ProcessState::Exited);
    assert_eq!(status.exit_code, None);

    // `wait_exited` observes the main child's exit; `cgroup.kill` reaping the
    // detached `setsid` grandchild and removing the sub-cgroup dir completes
    // asynchronously right after. Wait briefly before asserting cleanup.
    let cleanup_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while (proc_dir.exists() || test_kill_process(orphan_pid).is_ok())
        && tokio::time::Instant::now() < cleanup_deadline
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        !proc_dir.exists(),
        "sub-cgroup dir must be removed after cgroup.kill"
    );
    assert!(
        test_kill_process(orphan_pid).is_err(),
        "setsid grandchild must be dead after cgroup.kill"
    );
    let idle_after: bool = host
        .call(
            METHOD_RECOVERY_IDLE,
            &RecoveryParams {
                proof: RecoveryProof::FileJobs,
            },
        )
        .await;
    assert!(
        idle_after,
        "prove_quiescent / recovery_idle must return quiet after cgroup.kill"
    );
}

async fn run_orphan_kill_proof(
    tenant: &Arc<afg_agent::Tenant>,
    tenant_dir: &Path,
    workspace: &Path,
    pid_file: &Path,
    script: &str,
) {
    let (host_end, guest_end) = UnixStream::pair().unwrap();
    let server = afg_agent::streamed(guest_end).with_tenant(Arc::clone(tenant));
    let root_path = workspace.to_path_buf();
    let serving = tokio::spawn(async move { server.serve(&root_path).await });

    let mut host = TestHost::over(host_end);
    let (process_id, orphan_pid) = spawn_and_await_orphan(&mut host, pid_file, script).await;
    let proc_dir = assert_orphan_active(&mut host, tenant_dir, process_id).await;
    assert_orphan_killed_and_quiescent(&mut host, &proc_dir, process_id, orphan_pid).await;

    drop(host);
    serving.await.unwrap().unwrap();
}
