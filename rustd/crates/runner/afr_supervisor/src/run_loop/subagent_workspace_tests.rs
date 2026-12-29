#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use af_guest_wire::error::Result;
use af_guest_wire::{Ending, Stream};
use af_wire::subagent_verb::ShareOverlay;
use afr_agent::OverlayOutcome;
use afr_guest_client::{Events, GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;

use super::{apply_overlay, capture_repos_diff, checkout_branch, resolve_head_oid};
use crate::run_loop::subagent_overlay::{
    OVERLAY_REPO_HEADER, OVERLAY_TRUNCATED_HEADER, SHARE_OVERLAY_MAX_BYTES,
    TRUNCATED_STAT_MAX_BYTES, is_safe_lane_component,
};

async fn capture_git_diff(
    agent: &dyn GuestAgent,
    cwd: &str,
    base_oid: Option<&str>,
) -> Option<String> {
    let mut base_oids = BTreeMap::new();
    if let Some(oid) = base_oid {
        base_oids.insert(cwd.to_owned(), oid.to_owned());
    }
    capture_repos_diff(agent, &[cwd.to_owned()], &base_oids).await
}

#[derive(Debug)]
struct ScriptedAgent {
    responses: Mutex<VecDeque<(Ending, Vec<u8>)>>,
    spawns: Mutex<Vec<(Option<String>, Vec<String>)>>,
    written: Mutex<Vec<(String, String)>>,
    deleted: Mutex<Vec<String>>,
    fail_write: bool,
}

impl ScriptedAgent {
    fn new(responses: Vec<(Ending, Vec<u8>)>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            spawns: Mutex::new(Vec::new()),
            written: Mutex::new(Vec::new()),
            deleted: Mutex::new(Vec::new()),
            fail_write: false,
        }
    }

    fn written_paths(&self) -> Vec<String> {
        self.written
            .lock()
            .unwrap()
            .iter()
            .map(|(path, _)| path.clone())
            .collect()
    }
}

#[async_trait::async_trait]
impl GuestAgent for ScriptedAgent {
    async fn spawn(&self, spawn: &Spawn) -> Result<Process> {
        self.spawns.lock().unwrap().push((
            spawn.working_directory().map(str::to_owned),
            spawn.argv().to_vec(),
        ));
        let (ending, stdout) = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or((Ending::Exited(0), Vec::new()));
        let (feed, events) = Events::keeping(SHARE_OVERLAY_MAX_BYTES * 2);
        if !stdout.is_empty() {
            feed.output(Stream::Stdout, Bytes::from(stdout));
        }
        feed.end(ending, false);
        Ok(Process {
            id: ProcessId::new(1),
            events,
        })
    }

    async fn write(&self, _process: ProcessId, _data: Bytes) -> Result<()> {
        Ok(())
    }

    async fn kill(&self, _process: ProcessId) -> Result<()> {
        Ok(())
    }

    async fn write_file(&self, path: &str, data: Bytes) -> Result<()> {
        if self.fail_write {
            return Err(std::io::Error::other("write refused").into());
        }
        self.written
            .lock()
            .unwrap()
            .push((path.to_owned(), String::from_utf8_lossy(&data).into_owned()));
        Ok(())
    }

    async fn delete_file(&self, path: &str) -> Result<()> {
        self.deleted.lock().unwrap().push(path.to_owned());
        Ok(())
    }
}

#[tokio::test]
async fn capture_git_diff_uses_safe_flags_and_warns_with_stat_when_oversized() {
    assert_eq!(SHARE_OVERLAY_MAX_BYTES, 4 * 1024 * 1024);

    let ok_agent = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), b"diff --git a/x b/x\n".to_vec()),
    ]);
    let patch = capture_git_diff(&ok_agent, "repo", None).await;
    assert_eq!(patch.as_deref(), Some("diff --git a/x b/x\n"));
    let (_, first_spawn) = ok_agent.spawns.lock().unwrap().first().cloned().unwrap();
    assert!(
        first_spawn
            .iter()
            .any(|arg| arg == "core.hooksPath=/dev/null")
    );
    assert!(first_spawn.iter().any(|arg| arg == "core.fsmonitor=false"));
    assert!(
        first_spawn
            .iter()
            .any(|arg| arg == "protocol.file.allow=never")
    );

    // With a starting base OID, diff compares staged tree against that base so
    // commits created by the `share` subagent are included in the overlay patch.
    let base_oid = "0123456789abcdef0123456789abcdef01234567";
    let head_agent = ScriptedAgent::new(vec![(
        Ending::Exited(0),
        format!("{base_oid}\n").into_bytes(),
    )]);
    assert_eq!(
        resolve_head_oid(&head_agent, "repo").await.as_deref(),
        Some(base_oid)
    );
    let committed_agent = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (
            Ending::Exited(0),
            b"diff --git a/c b/c\n+committed\n".to_vec(),
        ),
    ]);
    let committed_patch = capture_git_diff(&committed_agent, "repo", Some(base_oid)).await;
    assert_eq!(
        committed_patch.as_deref(),
        Some("diff --git a/c b/c\n+committed\n")
    );
    let (_, diff_spawn) = committed_agent
        .spawns
        .lock()
        .unwrap()
        .get(1)
        .cloned()
        .unwrap();
    assert!(diff_spawn.ends_with(&[
        "diff".to_owned(),
        "--cached".to_owned(),
        "--binary".to_owned(),
        base_oid.to_owned(),
        "--".to_owned(),
    ]));

    let failed_add = ScriptedAgent::new(vec![(Ending::Exited(1), Vec::new())]);
    assert_eq!(capture_git_diff(&failed_add, "repo", None).await, None);

    // A diff over 4 MiB never returns `None`; it captures `--stat` and emits an
    // explicit truncation notice so the parent knows changes were not applied.
    let oversized = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), vec![b'a'; SHARE_OVERLAY_MAX_BYTES + 1]),
        (
            Ending::Exited(0),
            b" big.bin | Bin 0 -> 5000000 bytes\n 1 file changed\n".to_vec(),
        ),
    ]);
    let notice = capture_git_diff(&oversized, "repo", Some(base_oid))
        .await
        .unwrap();
    assert!(notice.starts_with(OVERLAY_TRUNCATED_HEADER), "{notice}");
    assert!(notice.contains("big.bin"), "{notice}");
    let (_, stat_spawn) = oversized.spawns.lock().unwrap().get(2).cloned().unwrap();
    assert!(stat_spawn.ends_with(&[
        "diff".to_owned(),
        "--cached".to_owned(),
        "--stat".to_owned(),
        base_oid.to_owned(),
        "--".to_owned(),
    ]));
}

#[tokio::test]
async fn multi_repo_capture_and_apply_cover_every_bound_repository() {
    let repos = vec!["repo-a".to_owned(), "repo-b".to_owned()];
    let mut bases = BTreeMap::new();
    bases.insert("repo-a".to_owned(), "a".repeat(40));
    bases.insert("repo-b".to_owned(), "b".repeat(40));
    let capture_agent = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (
            Ending::Exited(0),
            b"diff --git a/a.rs b/a.rs\n+a\n".to_vec(),
        ),
        (Ending::Exited(0), Vec::new()),
        (
            Ending::Exited(0),
            b"diff --git a/b.rs b/b.rs\n+b\n".to_vec(),
        ),
    ]);
    let combined = capture_repos_diff(&capture_agent, &repos, &bases)
        .await
        .unwrap();
    assert!(combined.contains(&format!("{OVERLAY_REPO_HEADER}repo-a\n")));
    assert!(combined.contains(&format!("{OVERLAY_REPO_HEADER}repo-b\n")));
    assert!(combined.contains("diff --git a/a.rs b/a.rs"));
    assert!(combined.contains("diff --git a/b.rs b/b.rs"));

    let apply_agent = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), Vec::new()),
    ]);
    let overlay = ShareOverlay {
        child_lane_id: Cow::Borrowed("lane-multi"),
        role: Cow::Borrowed("worker"),
        branch: Cow::Borrowed("agentsfleet/subagent/lane-multi"),
        checkpoint_id: None,
        diff_patch: Some(Cow::Owned(combined)),
    };
    assert_eq!(
        apply_overlay(&apply_agent, &repos, &overlay).await,
        vec![
            OverlayOutcome::Applied("repo-a".into()),
            OverlayOutcome::Applied("repo-b".into())
        ]
    );
    assert_eq!(
        apply_overlay(&apply_agent, &["other".into()], &overlay).await,
        vec![
            OverlayOutcome::UnknownRepository,
            OverlayOutcome::UnknownRepository
        ]
    );
    assert_eq!(
        apply_agent.written_paths(),
        vec![
            "repo-a/.agentsfleet_overlay_lane-multi.patch",
            "repo-b/.agentsfleet_overlay_lane-multi.patch",
        ]
    );
    assert_eq!(
        *apply_agent.deleted.lock().unwrap(),
        vec![
            "repo-a/.agentsfleet_overlay_lane-multi.patch",
            "repo-b/.agentsfleet_overlay_lane-multi.patch",
        ]
    );
}

#[tokio::test]
async fn multi_repo_overflow_stays_strictly_within_share_overlay_max_bytes() {
    let repos = vec!["repo-a".to_owned(), "repo-b".to_owned()];
    let bases = BTreeMap::new();
    // repo-a consumes nearly the entire 4 MiB cap; repo-b overflows and emits a
    // 64 KiB --stat summary. Framing headers + truncated notice must remain
    // strictly <= SHARE_OVERLAY_MAX_BYTES.
    let mut near_cap_patch = vec![b'a'; SHARE_OVERLAY_MAX_BYTES - 1024];
    near_cap_patch.push(b'\n');
    let huge_stat = vec![b's'; TRUNCATED_STAT_MAX_BYTES];
    let agent = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), near_cap_patch),
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), vec![b'b'; 8192]),
        (Ending::Exited(0), huge_stat),
    ]);
    let combined = capture_repos_diff(&agent, &repos, &bases).await.unwrap();
    assert!(
        combined.len() <= SHARE_OVERLAY_MAX_BYTES,
        "combined overlay ({} bytes) exceeded cap ({SHARE_OVERLAY_MAX_BYTES})",
        combined.len()
    );
    assert!(combined.starts_with(&format!("{OVERLAY_REPO_HEADER}repo-a\n")));
    assert!(combined.contains(&format!(
        "{OVERLAY_REPO_HEADER}repo-b\n{OVERLAY_TRUNCATED_HEADER}\n"
    )));
}

#[path = "subagent_overlay_apply_tests.rs"]
mod apply_tests;

#[tokio::test]
async fn non_utf8_diff_cannot_be_sent_as_a_corrupted_patch() {
    let agent = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), vec![0xff]),
        (Ending::Exited(0), b"changed.bin".to_vec()),
    ]);
    let result = capture_git_diff(&agent, "repo", None).await.unwrap();
    assert!(result.starts_with(OVERLAY_TRUNCATED_HEADER));
    assert!(result.contains("changed.bin"));
    assert!(!result.contains('\u{fffd}'));
}
