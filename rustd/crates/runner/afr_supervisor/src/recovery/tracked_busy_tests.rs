//! Unit coverage for guest-isolated tracked-file discovery (`tracked.rs`) and
//! busy-object registration refusal/expiry edges (`busy.rs`).
#![expect(
    clippy::expect_used,
    reason = "test module: unmet assertions fail loudly"
)]

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use af_core::{clock, id::Uuid7};
use af_guest_wire::{Ending, Stream};
use af_wire::durable_task::{
    CheckpointCipher, CheckpointObject, CheckpointObjectStatus, CheckpointPlaintext,
    DurableTaskContext, DurableTaskTarget,
};
use afr_engine::{Environment, Granted, Quiescence, Sandbox, SandboxState};
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::Object;
use super::busy::{self, BusyBudget};
use super::catalog::Catalog;
use super::tracked::tracked_paths;
use super::uploads::Publisher;
use crate::config::RuntimePolicy;

#[derive(Debug)]
struct ScriptedSandbox {
    id: Uuid7,
    agent: ScriptedAgent,
}

#[derive(Debug)]
struct ScriptedAgent {
    replies: Mutex<VecDeque<(Ending, Vec<u8>)>>,
}

impl ScriptedAgent {
    fn new(replies: Vec<(Ending, Vec<u8>)>) -> Self {
        Self {
            replies: Mutex::new(VecDeque::from(replies)),
        }
    }
}

#[async_trait::async_trait]
impl GuestAgent for ScriptedAgent {
    async fn spawn(&self, _: &Spawn) -> af_guest_wire::Result<Process> {
        let (ending, bytes) = self
            .replies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
            .unwrap_or((Ending::Exited(1), Vec::new()));
        let (feed, events) = afr_guest_client::Events::keeping(bytes.len().max(64));
        if !bytes.is_empty() {
            feed.output(Stream::Stdout, Bytes::from(bytes));
        }
        feed.end(ending, false);
        Ok(Process {
            id: ProcessId::new(1),
            events,
        })
    }

    async fn write(&self, _: ProcessId, _: Bytes) -> af_guest_wire::Result<()> {
        Ok(())
    }

    async fn kill(&self, _: ProcessId) -> af_guest_wire::Result<()> {
        Ok(())
    }
}

#[async_trait::async_trait]
impl Sandbox for ScriptedSandbox {
    fn id(&self) -> &Uuid7 {
        &self.id
    }
    fn environment(&self) -> &Environment {
        unreachable!()
    }
    fn granted(&self) -> &Granted {
        unreachable!()
    }
    fn agent(&self) -> &dyn GuestAgent {
        &self.agent
    }
    fn state(&self) -> SandboxState {
        SandboxState::Running
    }
    async fn quiesce(&self) -> afr_engine::Result<Quiescence> {
        unreachable!()
    }
    async fn park(
        self: Box<Self>,
        _: afr_engine::ParkMode,
    ) -> afr_engine::Result<Box<dyn afr_engine::Parked>> {
        unreachable!()
    }
    async fn egress(&mut self, _: afr_engine::EgressPlan<'_>) -> afr_engine::Result<()> {
        Ok(())
    }
    fn snapshots(&self) -> Option<&dyn afr_engine::Snapshots> {
        None
    }
    async fn kill(&self) -> afr_engine::Killed {
        unreachable!()
    }
    async fn destroy(self: Box<Self>) -> afr_engine::Result<()> {
        Ok(())
    }
}

fn api_only_task() -> DurableTaskContext<'static> {
    DurableTaskContext {
        durable_task_id: Cow::Borrowed("019f0000-0000-7000-8000-000000000001"),
        title: Cow::Borrowed("edge"),
        originating_item_id: Cow::Borrowed("019f0000-0000-7000-8000-000000000002"),
        target: DurableTaskTarget::ApiOnly,
        generation: 1,
        stop_generation: 0,
        objective: Cow::Borrowed("edge"),
        goal_digest: Cow::Borrowed("00"),
        questions: Vec::new(),
        state: af_wire::durable_task::DurableTaskState::Running,
        covered_input_sequence: 0,
        input_sequence: 0,
        effect_cursor: 0,
        confirmed_effect_watermark: 0,
        checkpoint_id: None,
        checkpoint_generation: None,
        checkpoint_commit_oid: None,
        expires_at: clock::now(),
        limits: af_wire::durable_task::DurableTaskLimits::default(),
        usage: af_wire::durable_task::DurableTaskUsage::default(),
    }
}

#[tokio::test]
async fn tracked_paths_handles_root_success_invalid_utf8_overflow_and_git_fallback() {
    let id =
        Uuid7::parse("019f0000-0000-7000-8000-000000000001").unwrap_or_else(|_| unreachable!());
    let task = api_only_task();

    // 1. Root git ls-files succeeds with valid path + non-UTF8 segment (`tracked.rs:36,84`).
    let mut out = b"src/lib.rs\0".to_vec();
    out.extend_from_slice(&[0xff, 0xfe, 0]);
    let ok_sb = ScriptedSandbox {
        id: id.clone(),
        agent: ScriptedAgent::new(vec![(Ending::Exited(0), out)]),
    };
    let paths = tracked_paths(&ok_sb, &task, &[]).await;
    assert!(paths.contains("src/lib.rs"));
    assert_eq!(paths.len(), 1);

    // 2. Failing git falls back to base_paths filtering `.git` (`tracked.rs:40`).
    let fail_sb = ScriptedSandbox {
        id: id.clone(),
        agent: ScriptedAgent::new(vec![(Ending::Exited(1), Vec::new())]),
    };
    let fallback = tracked_paths(
        &fail_sb,
        &task,
        &[".git/HEAD".to_owned(), "README.md".to_owned()],
    )
    .await;
    assert!(fallback.contains("README.md"));
    assert!(!fallback.contains(".git/HEAD"));

    // 3. Stdout exceeding 32 MiB triggers overflow fallback (`tracked.rs:68`).
    let big_sb = ScriptedSandbox {
        id,
        agent: ScriptedAgent::new(vec![(Ending::Exited(0), vec![b'a'; 33 * 1024 * 1024])]),
    };
    let overflowed = tracked_paths(&big_sb, &task, &["keep.txt".to_owned()]).await;
    assert!(overflowed.contains("keep.txt"));
}

#[tokio::test]
async fn busy_register_fails_without_budget_and_when_operation_deadline_lapsed() {
    struct AlwaysBusy {
        deadline: Option<jiff::Timestamp>,
        stop: CancellationToken,
    }
    impl Publisher for AlwaysBusy {
        fn register(
            &mut self,
            descriptors: Vec<CheckpointPlaintext>,
        ) -> impl Future<Output = crate::Result<Vec<Object>>> {
            std::future::ready(Ok(descriptors
                .into_iter()
                .map(|plaintext| {
                    Object::from(CheckpointObject {
                        object_id: "019f0000-0000-7000-8000-000000000010".to_owned(),
                        repository: String::new(),
                        plaintext,
                        status: CheckpointObjectStatus::Busy,
                        cipher: CheckpointCipher::Plain,
                        nonce: None,
                        data_key: None,
                        ciphertext_sha256: None,
                        ciphertext_length: None,
                        transfer: None,
                    })
                })
                .collect()))
        }
        async fn registered(&mut self, _: &[Object], _: usize) {}
        fn upload_batch(
            &mut self,
            _: Vec<(Object, Zeroizing<Vec<u8>>)>,
        ) -> impl Future<Output = crate::Result<Vec<String>>> {
            std::future::ready(Ok(Vec::new()))
        }
        fn busy_budget(&self) -> Option<BusyBudget<'_>> {
            self.deadline.map(|operation_deadline| BusyBudget {
                runtime: RuntimePolicy::default(),
                operation_deadline,
                stop: &self.stop,
            })
        }
    }

    let catalog = Catalog::build(
        None,
        Zeroizing::new(b"history".to_vec()),
        Vec::new(),
        &CancellationToken::new(),
    )
    .unwrap_or_else(|_| unreachable!());

    // No busy budget -> fails immediately (`busy.rs:44`).
    let mut no_budget = AlwaysBusy {
        deadline: None,
        stop: CancellationToken::new(),
    };
    let _no_budget_err = busy::register(&mut no_budget, &catalog)
        .await
        .expect_err("missing busy budget must fail");

    // Already-lapsed operation deadline -> fails immediately (`busy.rs:52`).
    let mut expired = AlwaysBusy {
        deadline: Some(clock::before(clock::now(), Duration::from_secs(5))),
        stop: CancellationToken::new(),
    };
    let _expired_err = busy::register(&mut expired, &catalog)
        .await
        .expect_err("expired busy budget must fail");
}
