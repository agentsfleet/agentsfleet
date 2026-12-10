//! Recovery scenarios drive native requests and actual workspace files.
#![expect(clippy::unwrap_used, reason = "test fixtures must fail loudly")]

mod build_cache_trim;
mod capture;
mod capture_base;
mod capture_busy;
mod inventory;
mod layout;
mod restore;
mod session;
mod turn_ack;

use crate::client::{Call, ControlPlane, Verb};
use crate::test_support::{Answer, Calls, json, plane};
use af_core::{clock, id::Uuid7};
use af_wire::durable_task::{
    CHECKPOINT_FORMAT, CheckpointAuthorizationInput, CheckpointAuthorizations,
    CheckpointCommitInput, CheckpointEntry, CheckpointMode, CheckpointObject,
    CheckpointObjectStatus, CheckpointObjectsInput, CheckpointObjectsPage, CheckpointPage,
    CheckpointPageInput, CheckpointPin, CheckpointPlan, CheckpointPlanInput,
    CheckpointUploadsInput, DurableTaskContext, DurableTaskLimits, DurableTaskState,
    DurableTaskTarget, DurableTaskUsage,
};
use serde::de::DeserializeOwned;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

const ID: &str = "019f0000-0000-7000-8000-000000000001";
const PAGE: &str = "019f0000-0000-7000-8000-000000000002";
const BASE_PAGE: &str = "019f0000-0000-7000-8000-000000000003";
const FENCE: u64 = 31;

fn toolbox() -> String {
    "a".repeat(64)
}

/// Where the fixture's files are taken: its toolbox, in a fake sandbox.
fn taken() -> crate::recovery::Taken {
    crate::recovery::Taken {
        toolbox: toolbox(),
        sandbox: Some(crate::test_support::recorded()),
    }
}

fn task() -> DurableTaskContext<'static> {
    DurableTaskContext {
        durable_task_id: ID.into(),
        title: "lint-fixer".into(),
        originating_item_id: ID.into(),
        target: DurableTaskTarget::ApiOnly,
        generation: 7,
        stop_generation: 0,
        objective: "Repair the admitted defect".into(),
        goal_digest: "b".repeat(64).into(),
        questions: vec![],
        state: DurableTaskState::Running,
        covered_input_sequence: 3,
        input_sequence: 3,
        effect_cursor: 2,
        confirmed_effect_watermark: 2,
        checkpoint_id: Some(ID.into()),
        checkpoint_generation: Some(1),
        checkpoint_commit_oid: None,
        expires_at: clock::after(clock::now(), Duration::from_hours(1)),
        limits: DurableTaskLimits::default(),
        usage: DurableTaskUsage::default(),
    }
}

fn plan() -> CheckpointPlan {
    let deadline = clock::after(clock::now(), Duration::from_mins(15));
    CheckpointPlan {
        parent: None,
        chain: Vec::new(),
        checkpoint_id: ID.to_owned(),
        generation: 1,
        base_id: None,
        mode: CheckpointMode::Incremental,
        repository: "owner/repository".to_owned(),
        format_version: CHECKPOINT_FORMAT,
        toolbox_digest: toolbox(),
        sandbox: Some(crate::test_support::recorded()),
        page_ids: vec![PAGE.to_owned()],
        base_page_ids: vec![],
        base_manifest_root: None,
        base_commit_oid: None,
        manifest_root: None,
        history_digest: None,
        covered_input_sequence: 3,
        effect_watermark: 2,
        expires_at: deadline,
        pin: CheckpointPin {
            id: ID.to_owned(),
            resource_version: 1,
            operation_deadline: deadline,
            expires_at: deadline,
        },
        replayed: false,
    }
}

fn page(entries: Vec<CheckpointEntry>) -> CheckpointPage {
    CheckpointPage {
        page_number: 0,
        entries,
        history_objects: vec![],
        cache_trimmed: false,
    }
}

fn root(id: &str, page: &CheckpointPage) -> String {
    let digest = af_core::etag::sha256_hex(&serde_json::to_vec(page).unwrap());
    af_crypto::checkpoint_digest::manifest_root([(id, digest.as_str())])
}

fn body<T: DeserializeOwned>(call: &Call) -> T {
    serde_json::from_slice(call.body.as_ref().unwrap()).unwrap()
}

/// The existing daemon seam owns only remote responses; capture, hashing,
/// encryption, page assembly, validation and filesystem writes remain real.
#[derive(Debug)]
struct Archive {
    plan: CheckpointPlan,
    pages: BTreeMap<String, CheckpointPage>,
    objects: BTreeMap<String, serde_json::Value>,
}

impl Archive {
    fn empty() -> Self {
        Self {
            plan: plan(),
            pages: BTreeMap::new(),
            objects: BTreeMap::new(),
        }
    }

    fn saved(entries: Vec<CheckpointEntry>) -> Self {
        let page = page(entries);
        let mut archive = Self::empty();
        archive.plan.manifest_root = Some(root(PAGE, &page));
        archive.plan.history_digest = Some(af_crypto::checkpoint_digest::history_root(
            std::iter::empty::<(&str, &str, u64)>(),
        ));
        archive.pages.insert(PAGE.to_owned(), page);
        archive
    }

    fn respond(&mut self, call: &Call) -> Answer {
        match call.verb {
            Verb::Progress => json(&serde_json::json!({})),
            Verb::DurableTaskCheckpointPlan => self.planned(call),
            Verb::DurableTaskCheckpointObjectsRegister => self.registered(call),
            Verb::DurableTaskCheckpointPageWrite => self.written(call),
            Verb::DurableTaskCheckpointCommit => self.committed(call),
            Verb::DurableTaskCheckpointUploads => self.uploaded(call),
            Verb::DurableTaskCheckpointAuthorizations => self.authorized(call),
            Verb::DurableTaskCheckpointPage => self.read_page(call),
            Verb::DurableTaskCheckpointPin => self.renewed(call),
            Verb::DurableTaskCheckpointPinRelease => released(call),
            _ => Answer::Fail(crate::error::config("unexpected recovery request")),
        }
    }
    fn planned(&self, call: &Call) -> Answer {
        let input: CheckpointPlanInput = body(call);
        assert_eq!(input.fencing_token, FENCE);
        assert_eq!(input.durable_task.generation, 7);
        assert_eq!(input.durable_task.durable_task_id, ID);
        assert_eq!(input.page_count, 1);
        json(&self.plan)
    }

    fn registered(&mut self, call: &Call) -> Answer {
        let input: CheckpointObjectsInput = body(call);
        assert_eq!(input.fencing_token, FENCE);
        assert_eq!(input.pin_id, ID);
        let items: Vec<_> = input
            .objects
            .into_iter()
            .enumerate()
            .map(|(index, plaintext)| CheckpointObject {
                object_id: format!("019f0000-0000-7000-8000-{:012}", index + 10),
                repository: self.plan.repository.clone(),
                plaintext,
                status: CheckpointObjectStatus::Reused,
                cipher: af_wire::durable_task::CheckpointCipher::default(),
                nonce: None,
                data_key: None,
                ciphertext_sha256: None,
                ciphertext_length: None,
                transfer: None,
            })
            .collect();
        for object in &items {
            self.objects.insert(
                object.object_id.clone(),
                serde_json::to_value(object).unwrap(),
            );
        }
        json(&CheckpointObjectsPage {
            items,
            next_cursor: None,
        })
    }

    fn written(&mut self, call: &Call) -> Answer {
        let input: CheckpointPageInput = body(call);
        assert_eq!(input.fencing_token, FENCE);
        assert_eq!(input.pin_id, ID);
        assert_eq!(
            input.digest,
            af_core::etag::sha256_hex(&serde_json::to_vec(&input.contents).unwrap())
        );
        self.pages.insert(PAGE.to_owned(), input.contents.clone());
        json(&input.contents)
    }

    fn committed(&mut self, call: &Call) -> Answer {
        let input: CheckpointCommitInput = body(call);
        assert_eq!(input.fencing_token, FENCE);
        assert_eq!(input.pin_id, ID);
        assert_eq!(
            Some(&input.manifest_root),
            self.pages.get(PAGE).map(|page| root(PAGE, page)).as_ref()
        );
        self.plan.manifest_root = Some(input.manifest_root);
        self.plan.history_digest = Some(input.history_digest);
        self.plan.covered_input_sequence = input.covered_input_sequence;
        self.plan.effect_watermark = input.effect_watermark;
        json(&self.plan)
    }

    fn uploaded(&mut self, call: &Call) -> Answer {
        let input: CheckpointUploadsInput = body(call);
        assert_eq!(input.fencing_token, FENCE);
        assert_eq!(input.pin_id, ID);
        let mut items = Vec::new();
        for descriptor in input.objects {
            let value = self.objects.get_mut(&descriptor.object_id).unwrap();
            value["ciphertext_sha256"] = descriptor.ciphertext_sha256.into();
            value["ciphertext_length"] = descriptor.ciphertext_length.into();
            value["status"] = "reused".into();
            items.push(serde_json::from_value::<CheckpointObject>(value.clone()).unwrap());
        }
        json(&CheckpointObjectsPage {
            items,
            next_cursor: None,
        })
    }

    fn authorized(&self, call: &Call) -> Answer {
        let input: CheckpointAuthorizationInput = body(call);
        assert_eq!(input.fencing_token, FENCE);
        let objects = input
            .object_ids
            .iter()
            .map(|id| serde_json::from_value(self.objects.get(id).cloned().unwrap()).unwrap())
            .collect();
        json(&CheckpointAuthorizations {
            plan: self.plan.clone(),
            objects,
        })
    }

    fn read_page(&self, call: &Call) -> Answer {
        let id = call
            .path
            .split('?')
            .next()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap();
        assert!(call.path.contains("fencing_token=31"));
        self.pages.get(id).map(json).unwrap()
    }

    fn renewed(&mut self, _call: &Call) -> Answer {
        self.plan.pin.resource_version += 1;
        self.plan.pin.expires_at = self.plan.pin.operation_deadline;
        json(&self.plan.pin)
    }
}

fn remote(
    archive: Archive,
    intercept: impl Fn(&Call, &mut Archive) -> Option<Answer> + Send + Sync + 'static,
) -> (ControlPlane, Calls, Arc<Mutex<Archive>>) {
    let saved = Arc::new(Mutex::new(archive));
    let remote = Arc::clone(&saved);
    let (plane, calls) = plane(move |call| {
        let mut state = remote.lock().unwrap();
        intercept(call, &mut state).unwrap_or_else(|| state.respond(call))
    });
    (plane, calls, saved)
}

/// Native activity has no reply; read through its terminal phase before inspecting the transcript.
async fn drain(calls: &mut Calls) -> Vec<Call> {
    crate::test_support::bounded("terminal native recovery activity", async {
        let mut observed = Vec::new();
        loop {
            let call = calls.recv().await.unwrap();
            let done = if call.verb == Verb::Progress {
                let value: serde_json::Value = body(&call);
                matches!(
                    value
                        .pointer("/frames/0/durable_task_transfer_progress/phase")
                        .and_then(serde_json::Value::as_str),
                    Some("saved" | "restored" | "failed")
                )
            } else {
                false
            };
            observed.push(call);
            if done {
                observed.extend(crate::test_support::drain(calls));
                return observed;
            }
        }
    })
    .await
}

fn config_failure(error: &crate::Error, expected: &str) {
    assert!(
        matches!(error.kind(), crate::error::ErrorKind::Config { detail } if *detail == expected),
        "{error}"
    );
    assert!(!error.is_retryable());
}

fn phases(calls: &[Call]) -> Vec<String> {
    calls
        .iter()
        .filter(|call| call.verb == Verb::Progress)
        .map(|call| {
            let value: serde_json::Value = body(call);
            value
                .pointer("/frames/0/durable_task_transfer_progress/phase")
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

fn id() -> Uuid7 {
    Uuid7::parse(ID).unwrap()
}

/// A healthy daemon's answer to a restore's pin release, which names the
/// run's fence.
fn released(call: &Call) -> Answer {
    assert!(
        call.path.ends_with(&format!("?fencing_token={FENCE}")),
        "a release names the run's fence: {}",
        call.path
    );
    Answer::Reply(bytes::Bytes::new())
}
