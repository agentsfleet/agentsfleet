#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::Mutex;

use af_guest_wire::error::Result;
use af_guest_wire::{Ending, Stream};
use af_wire::subagent_verb::ShareOverlay;
use afr_guest_client::{Events, GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;

use super::{
    SHARE_OVERLAY_MAX_BYTES, apply_overlay, capture_git_diff, checkout_branch,
    is_safe_lane_component, resolve_head_oid,
};

#[derive(Debug)]
struct ScriptedAgent {
    responses: Mutex<VecDeque<(Ending, Vec<u8>)>>,
    spawns: Mutex<Vec<Vec<String>>>,
    written: Mutex<Vec<String>>,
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
}

#[async_trait::async_trait]
impl GuestAgent for ScriptedAgent {
    async fn spawn(&self, spawn: &Spawn) -> Result<Process> {
        self.spawns.lock().unwrap().push(spawn.argv().to_vec());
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

    async fn write_file(&self, path: &str, _data: Bytes) -> Result<()> {
        if self.fail_write {
            return Err(std::io::Error::other("write refused").into());
        }
        self.written.lock().unwrap().push(path.to_owned());
        Ok(())
    }

    async fn delete_file(&self, path: &str) -> Result<()> {
        self.deleted.lock().unwrap().push(path.to_owned());
        Ok(())
    }
}

#[tokio::test]
async fn capture_git_diff_uses_safe_flags_and_refuses_oversized_or_failed_stage() {
    let ok_agent = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), b"diff --git a/x b/x\n".to_vec()),
    ]);
    let patch = capture_git_diff(&ok_agent, "repo", None).await;
    assert_eq!(patch.as_deref(), Some("diff --git a/x b/x\n"));
    let first_spawn = ok_agent.spawns.lock().unwrap().first().cloned().unwrap();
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
    let diff_spawn = committed_agent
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

    let oversized = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), vec![b'a'; SHARE_OVERLAY_MAX_BYTES + 1]),
    ]);
    assert_eq!(capture_git_diff(&oversized, "repo", None).await, None);
}

#[tokio::test]
async fn apply_overlay_rejects_traversal_id_and_deletes_patch_via_agent_api() {
    assert!(is_safe_lane_component("019f-abc_123"));
    assert!(!is_safe_lane_component("../escape"));
    assert!(!is_safe_lane_component(""));

    let unsafe_agent = ScriptedAgent::new(vec![]);
    let bad = ShareOverlay {
        child_lane_id: Cow::Borrowed("../escape"),
        role: Cow::Borrowed("worker"),
        branch: Cow::Borrowed("b"),
        checkpoint_id: None,
        diff_patch: Some(Cow::Borrowed("diff --git a/x b/x\n")),
    };
    apply_overlay(&unsafe_agent, "repo", &bad).await;
    assert!(unsafe_agent.written.lock().unwrap().is_empty());

    let ok_agent = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), Vec::new()),
    ]);
    let good = ShareOverlay {
        child_lane_id: Cow::Borrowed("lane-1"),
        role: Cow::Borrowed("worker"),
        branch: Cow::Borrowed("b"),
        checkpoint_id: None,
        diff_patch: Some(Cow::Borrowed("diff --git a/x b/x\n")),
    };
    apply_overlay(&ok_agent, "repo", &good).await;
    assert_eq!(
        *ok_agent.written.lock().unwrap(),
        vec!["repo/.agentsfleet_overlay_lane-1.patch"]
    );
    assert_eq!(
        *ok_agent.deleted.lock().unwrap(),
        vec!["repo/.agentsfleet_overlay_lane-1.patch"]
    );

    // None diff_patch returns early without writing.
    let none_patch = ShareOverlay {
        diff_patch: None,
        ..good.clone()
    };
    apply_overlay(&ok_agent, ".", &none_patch).await;
    assert_eq!(ok_agent.written.lock().unwrap().len(), 1);

    // Failed write_file logs and returns without spawning git apply.
    let _capture = af_core::test_util::trace::Capture::install();
    let mut write_fail = ScriptedAgent::new(vec![]);
    write_fail.fail_write = true;
    apply_overlay(&write_fail, ".", &good).await;
    assert!(write_fail.spawns.lock().unwrap().is_empty());

    // Conflicting git apply retains the patch file instead of deleting it.
    let conflict_agent = ScriptedAgent::new(vec![(Ending::Exited(1), Vec::new())]);
    apply_overlay(&conflict_agent, ".", &good).await;
    assert_eq!(
        *conflict_agent.written.lock().unwrap(),
        vec![".agentsfleet_overlay_lane-1.patch"]
    );
    assert!(conflict_agent.deleted.lock().unwrap().is_empty());

    // Failed git checkout logs warning without panicking.
    let failed_checkout = ScriptedAgent::new(vec![(Ending::Exited(1), Vec::new())]);
    checkout_branch(&failed_checkout, ".", "agentsfleet/subagent/lane-1").await;
    assert_eq!(failed_checkout.spawns.lock().unwrap().len(), 1);
}
