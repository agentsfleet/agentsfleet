//! End-to-end build-cache eviction and restore proof over a 696 MiB untracked
//! `target/` tree, a 4 MiB `node_modules/` cache tree, tracked `dist/keep.txt`,
//! and required source edit under a 512 MiB build-cache ceiling.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write as _;

use af_core::etag::sha256_hex;
use af_wire::durable_task::{
    BuildCacheSettings, CHECKPOINT_BUILD_CACHE_KIND, CHECKPOINT_FILE_KIND, CheckpointCipher,
    CheckpointTier, CheckpointTransfer,
};
use afr_telemetry::{
    labels::{CacheTrimReason, CheckpointBundleTier},
    testing::{Recorded, Tally, scoped},
};
use base64::Engine as _;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::*;
use crate::{
    recovery::{BuildCachePolicy, Capture, Restore, Tree, transfer::http_tests::server},
    test_support::Lander,
};

const SMALL_FILES: usize = 16;
const SMALL_BYTES: usize = 256 * 1024;
const LARGE_FILES: usize = 174;
const LARGE_BYTES: usize = 4 * 1024 * 1024;
const EDIT_BYTES: usize = 10 * 1024;
const TRACKED_CONTENT: &[u8] = b"tracked dist asset must never trim\n";

struct StoreState {
    plan: CheckpointPlan,
    pages: BTreeMap<String, CheckpointPage>,
    objects: BTreeMap<String, CheckpointObject>,
    next_obj: u64,
    base_url: String,
}

impl StoreState {
    fn new(base_url: String) -> Self {
        Self {
            plan: Archive::empty().plan,
            pages: BTreeMap::new(),
            objects: BTreeMap::new(),
            next_obj: 1,
            base_url,
        }
    }

    fn object_url(&self, object_id: &str) -> String {
        let host_prefix = self
            .base_url
            .split("/ciphertext")
            .next()
            .unwrap_or(&self.base_url);
        format!("{host_prefix}/objects/{object_id}")
    }

    fn answer(&mut self, call: &Call) -> Answer {
        match call.verb {
            Verb::Progress => json(&serde_json::json!({})),
            Verb::DurableTaskCheckpointPlan => {
                let input: CheckpointPlanInput = body(call);
                self.plan.page_ids = (0..input.page_count)
                    .map(|idx| format!("019f0000-0000-7000-8000-{:012x}", 0x1000 + idx))
                    .collect();
                self.plan.manifest_root = None;
                json(&self.plan)
            }
            Verb::DurableTaskCheckpointObjectsRegister => self.register(call),
            Verb::DurableTaskCheckpointUploads => self.uploads(call),
            Verb::DurableTaskCheckpointPageWrite => self.write_page(call),
            Verb::DurableTaskCheckpointCommit => self.commit(call),
            Verb::DurableTaskCheckpointAuthorizations => self.authorize(call),
            Verb::DurableTaskCheckpointPage => self.read_page(call),
            Verb::DurableTaskCheckpointPin => json(&self.plan.pin),
            Verb::DurableTaskCheckpointPinRelease => Answer::Reply(bytes::Bytes::new()),
            _ => Answer::Fail(crate::error::config("unexpected verb")),
        }
    }

    fn register(&mut self, call: &Call) -> Answer {
        let input: CheckpointObjectsInput = body(call);
        let items: Vec<_> = input
            .objects
            .into_iter()
            .map(|plaintext| {
                let seq = self.next_obj;
                self.next_obj += 1;
                let object_id = format!("019f0000-0000-7000-8000-{seq:012x}");
                let mut nonce_bytes = [0_u8; af_crypto::NONCE_LEN];
                nonce_bytes[..8].copy_from_slice(&seq.to_be_bytes());
                let object = CheckpointObject {
                    object_id: object_id.clone(),
                    repository: self.plan.repository.clone(),
                    plaintext,
                    status: CheckpointObjectStatus::Missing,
                    cipher: CheckpointCipher::default(),
                    nonce: Some(base64::prelude::BASE64_STANDARD.encode(nonce_bytes)),
                    data_key: Some(
                        base64::prelude::BASE64_STANDARD.encode([0x42; af_crypto::KEY_LEN]),
                    ),
                    ciphertext_sha256: None,
                    ciphertext_length: None,
                    transfer: None,
                };
                self.objects.insert(object_id, object.clone());
                object
            })
            .collect();
        json(&CheckpointObjectsPage {
            items,
            next_cursor: None,
        })
    }

    fn uploads(&mut self, call: &Call) -> Answer {
        let input: CheckpointUploadsInput = body(call);
        let expires_at = clock::after(clock::now(), Duration::from_mins(5));
        let mut items = Vec::with_capacity(input.objects.len());
        for desc in input.objects {
            let url = self.object_url(&desc.object_id);
            let obj = self.objects.get_mut(&desc.object_id).unwrap();
            obj.ciphertext_sha256 = Some(desc.ciphertext_sha256);
            obj.ciphertext_length = Some(desc.ciphertext_length);
            obj.status = CheckpointObjectStatus::Missing;
            obj.transfer = Some(CheckpointTransfer {
                url,
                headers: BTreeMap::from([("if-none-match".to_owned(), "*".to_owned())]),
                expires_at,
            });
            items.push(obj.clone());
        }
        json(&CheckpointObjectsPage {
            items,
            next_cursor: None,
        })
    }

    fn write_page(&mut self, call: &Call) -> Answer {
        let input: CheckpointPageInput = body(call);
        let idx = usize::try_from(input.contents.page_number).unwrap();
        let Some(page_id) = self.plan.page_ids.get(idx).cloned() else {
            return Answer::Fail(crate::error::config("missing page id"));
        };
        self.pages.insert(page_id, input.contents.clone());
        json(&input.contents)
    }

    fn commit(&mut self, call: &Call) -> Answer {
        let input: CheckpointCommitInput = body(call);
        self.plan.manifest_root = Some(input.manifest_root);
        self.plan.history_digest = Some(input.history_digest);
        self.plan.covered_input_sequence = input.covered_input_sequence;
        self.plan.effect_watermark = input.effect_watermark;
        for object_id in input.uploaded {
            if let Some(obj) = self.objects.get_mut(&object_id) {
                obj.status = CheckpointObjectStatus::Reused;
            }
        }
        json(&self.plan)
    }

    fn authorize(&self, call: &Call) -> Answer {
        let input: CheckpointAuthorizationInput = body(call);
        let expires_at = clock::after(clock::now(), Duration::from_mins(5));
        let mut objects = Vec::with_capacity(input.object_ids.len());
        for id in &input.object_ids {
            let url = self.object_url(id);
            let Some(mut obj) = self.objects.get(id).cloned() else {
                return Answer::Fail(crate::error::config("missing object"));
            };
            obj.transfer = Some(CheckpointTransfer {
                url,
                headers: BTreeMap::new(),
                expires_at,
            });
            objects.push(obj);
        }
        json(&CheckpointAuthorizations {
            plan: self.plan.clone(),
            objects,
        })
    }

    fn read_page(&self, call: &Call) -> Answer {
        let page_id = call
            .path
            .split('?')
            .next()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap();
        let Some(page) = self.pages.get(page_id) else {
            return Answer::Fail(crate::error::config("missing page"));
        };
        json(page)
    }
}

fn populate_workspace(root: &std::path::Path) -> crate::Result<Vec<u8>> {
    fs::create_dir_all(root.join("target"))?;
    fs::create_dir_all(root.join("node_modules/pkg"))?;
    fs::create_dir_all(root.join("dist"))?;
    fs::create_dir_all(root.join("src"))?;
    fs::write(root.join("dist/keep.txt"), TRACKED_CONTENT)?;
    let source_edit = vec![b'S'; EDIT_BYTES];
    fs::write(root.join("src/edit.rs"), &source_edit)?;
    let small_buf = vec![b'a'; SMALL_BYTES];
    for idx in 0..SMALL_FILES {
        let mut f = File::create(root.join(format!("node_modules/pkg/a_small_{idx:03}.o")))?;
        f.write_all(&small_buf)?;
    }
    let mut large_buf = vec![b'z'; LARGE_BYTES];
    for idx in 0..LARGE_FILES {
        if let Some(prefix) = large_buf.get_mut(..8) {
            prefix.copy_from_slice(&(idx as u64).to_le_bytes());
        }
        let mut f = File::create(root.join(format!("target/z_blob_{idx:03}.bin")))?;
        f.write_all(&large_buf)?;
    }
    Ok(source_edit)
}

#[tokio::test]
async fn test_integration_oversized_build_cache_trims_without_blocking_task() -> crate::Result<()> {
    let workspace = tempfile::tempdir()?;
    let source_edit = populate_workspace(workspace.path())?;
    let total_target = SMALL_FILES * SMALL_BYTES + LARGE_FILES * LARGE_BYTES;
    assert_eq!(total_target, 700 * 1024 * 1024);

    let put_server = server::Server::put_sink().await.unwrap();
    let put_transfers = put_server.transfers();
    let state = Arc::new(Mutex::new(StoreState::new(
        put_server.endpoint().to_owned(),
    )));
    let state_for_plane = Arc::clone(&state);
    let (control, _calls) = plane(move |call| state_for_plane.lock().unwrap().answer(call));

    let settings = BuildCacheSettings {
        max_bytes: 512 * 1024 * 1024,
        ..BuildCacheSettings::default()
    };
    let tracked = BTreeSet::from(["dist/keep.txt".to_owned(), "src/edit.rs".to_owned()]);
    let identity = id();
    let task = task();
    let stop = CancellationToken::new();
    let (tally, recorded_rx) = Tally::new();

    let saved = scoped(tally, async {
        Capture {
            plane: &control,
            transfers: &put_transfers,
            run: &identity,
            workspace: &identity,
            fence: FENCE,
            task: &task,
            taken: &taken(),
            mode: CheckpointMode::Incremental,
            base: None,
            stop: &stop,
            lineage: None,
            slot: None,
            build_cache: Some(BuildCachePolicy {
                settings: &settings,
                tracked: &tracked,
            }),
        }
        .run(
            Some(&Tree::new(workspace.path().to_owned(), stop.clone())),
            Zeroizing::new(b"task history".to_vec()),
            Vec::new(),
        )
        .await
    })
    .await?;
    assert!(saved.manifest_root.is_some());

    let uploaded_ciphertexts = put_server.finish_puts().await.unwrap();
    assert!(!uploaded_ciphertexts.is_empty());

    assert_committed_tiers(&state.lock().unwrap(), &settings);
    assert_trim_metrics(&recorded_rx.try_iter().collect::<Vec<_>>());

    // Restore onto a second clean workspace and verify warning flag + intact required files.
    let get_server = server::Server::serving(uploaded_ciphertexts).await.unwrap();
    let get_transfers = get_server.transfers();
    state.lock().unwrap().base_url = get_server.endpoint().to_owned();
    let lander = Lander::on(&toolbox()).await;
    let mut restore_task = task;
    restore_task.checkpoint_id = Some(saved.checkpoint_id.clone().into());
    restore_task.checkpoint_generation = Some(saved.generation);
    let restored = Restore {
        plane: &control,
        transfers: &get_transfers,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &restore_task,
        stop: &stop,
    }
    .run(Some(lander.landing()))
    .await?;
    assert!(
        restored.cache_trimmed,
        "restore surfaced cache_trimmed warning"
    );
    assert_eq!(
        fs::read(lander.workspace().join("dist/keep.txt"))?,
        TRACKED_CONTENT
    );
    assert_eq!(
        fs::read(lander.workspace().join("src/edit.rs"))?,
        source_edit
    );
    assert_eq!(
        sha256_hex(&fs::read(
            lander.workspace().join("node_modules/pkg/a_small_000.o")
        )?),
        sha256_hex(&vec![b'a'; SMALL_BYTES])
    );
    assert!(!lander.workspace().join("target/z_blob_000.bin").exists());
    assert!(!lander.workspace().join("target/z_blob_173.bin").exists());
    get_server.finish().await.unwrap();
    Ok(())
}

fn assert_committed_tiers(guard: &StoreState, settings: &BuildCacheSettings) {
    let mut required_paths = BTreeSet::new();
    let mut cache_paths = BTreeSet::new();
    let mut cache_bytes = 0_u64;
    let mut any_trimmed = false;
    for page in guard.pages.values() {
        any_trimmed |= page.cache_trimmed;
        for entry in &page.entries {
            if let CheckpointEntry::File(file) = entry {
                let expected_kind = match file.tier {
                    CheckpointTier::Required => {
                        required_paths.insert(file.path.clone());
                        CHECKPOINT_FILE_KIND
                    }
                    CheckpointTier::BuildCache => {
                        cache_paths.insert(file.path.clone());
                        cache_bytes += file.size;
                        CHECKPOINT_BUILD_CACHE_KIND
                    }
                };
                for obj_id in file.objects() {
                    let kind = guard
                        .objects
                        .get(obj_id)
                        .map(|obj| obj.plaintext.kind.as_str());
                    assert_eq!(kind, Some(expected_kind));
                }
            }
        }
    }
    assert!(required_paths.contains("dist/keep.txt"));
    assert!(required_paths.contains("src/edit.rs"));
    assert!(
        any_trimmed,
        "trimmed checkpoint page carries cache_trimmed flag"
    );
    assert!(
        cache_bytes <= settings.max_bytes,
        "surviving cache fits 512 MiB cap"
    );
    assert!(cache_paths.contains("node_modules/pkg/a_small_000.o"));
    assert!(
        cache_paths.iter().all(|path| !path.starts_with("target/")),
        "largest cache directory target/ was evicted whole without leaving partial files"
    );
}

fn assert_trim_metrics(metrics: &[Recorded]) {
    assert!(
        metrics.iter().any(|item| matches!(
            item,
            Recorded::CheckpointCacheTrimmed(CacheTrimReason::ByteCap, count)
                if *count == crate::byte_count(LARGE_FILES)
        )),
        "expected byte_cap whole-directory eviction telemetry ({LARGE_FILES} files in target/), got {metrics:?}"
    );
    assert!(
        metrics.iter().any(|item| matches!(
            item,
            Recorded::CheckpointBundle(CheckpointBundleTier::Required, files) if *files >= 2
        )),
        "expected required bundle metric, got {metrics:?}"
    );
    assert!(
        metrics.iter().any(|item| matches!(
            item,
            Recorded::CheckpointBundle(CheckpointBundleTier::BuildCache, files) if *files >= 1
        )),
        "expected build_cache bundle metric, got {metrics:?}"
    );
}
