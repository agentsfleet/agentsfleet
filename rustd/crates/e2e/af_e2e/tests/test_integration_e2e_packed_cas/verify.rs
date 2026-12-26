//! Database, encryption, and zero-spool assertions for the packed CAS
//! streaming-restore end-to-end suite.
#![expect(
    clippy::expect_used,
    reason = "test assertions: unmet invariants must fail the suite loudly"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointContent, CheckpointEntry, CheckpointPage, CheckpointTier, DurableTaskState,
};
use afd_fleet::test_util::github::Server as GithubServer;

use super::s3_server::S3Server;
use crate::e2e::Scenario;

const DEADLINE: Duration = Duration::from_secs(90);
const POLL: Duration = Duration::from_millis(200);

/// Waits until `task` reaches `blocked` after `expected_runs` with a ready
/// checkpoint, then waits for the fleet's chat stop-report inbox to drain.
pub(super) async fn wait_for_blocked_generation(
    scene: &Scenario,
    task: &Uuid7,
    expected_runs: i64,
    github: &GithubServer,
) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut ready = false;
    while !ready && tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        ready = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM fleet.tasks \
              WHERE id = $1 AND status = $2 AND used_runs = $3 AND checkpoint_id IS NOT NULL)",
        )
        .bind(task)
        .bind(DurableTaskState::Blocked.as_str())
        .bind(expected_runs)
        .fetch_one(&mut *conn)
        .await
        .expect("poll task blocked run count");
        if !ready {
            tokio::time::sleep(POLL).await;
        }
    }
    let diag = if ready {
        String::new()
    } else {
        task_diagnostics(scene, task, github).await
    };
    assert!(
        ready,
        "task {task} did not reach blocked after {expected_runs} runs:\n{diag}"
    );
    wait_for_chat_inbox_empty(scene, task, github).await;
}

async fn wait_for_chat_inbox_empty(scene: &Scenario, task: &Uuid7, github: &GithubServer) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut empty = false;
    while !empty && tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        empty = sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM loops.active_turns \
              WHERE fleet_id = $1 AND durable_task_id IS NULL)",
        )
        .bind(&scene.fleet)
        .fetch_one(&mut *conn)
        .await
        .expect("poll chat inbox");
        if !empty {
            tokio::time::sleep(POLL).await;
        }
    }
    let diag = if empty {
        String::new()
    } else {
        task_diagnostics(scene, task, github).await
    };
    assert!(
        empty,
        "chat stop-report inbox did not drain for {task}:\n{diag}"
    );
}

async fn task_diagnostics(scene: &Scenario, task: &Uuid7, github: &GithubServer) -> String {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let rows: String = sqlx::query_scalar(
        "SELECT jsonb_pretty(jsonb_build_object( \
         'task', (SELECT jsonb_build_object('status', status, 'generation', generation, \
                  'checkpoint_id', checkpoint_id, 'head', target->>'head', \
                  'used_runs', used_runs) FROM fleet.tasks WHERE id = $1), \
         'runs', (SELECT jsonb_agg(jsonb_build_object('id', id, 'runner_id', runner_id, \
                  'status', status, 'generation', durable_task_generation) ORDER BY created_at) \
                  FROM loops.runs WHERE durable_task_id = $1), \
         'messages', (SELECT jsonb_agg(jsonb_build_object('actor', actor, 'status', status, \
                      'failure_reason', failure_reason, 'failure_detail', failure_detail, \
                      'answer_text', answer_text) ORDER BY sequence) \
                      FROM loops.done_turns WHERE durable_task_id = $1 OR actor = $2)))",
    )
    .bind(task)
    .bind(format!("durable_task_report:{task}"))
    .fetch_one(&mut *conn)
    .await
    .expect("read task diagnostics");
    format!("{rows}\n{}", github.evidence())
}

/// Proves Run #1 saved a format v2 AES-256-GCM checkpoint chain packing the
/// three small `required` files into one bundle, the `build_cache` file into
/// its own bundle, and storing zero plaintext in S3.
pub(super) async fn assert_format_v2_packed_and_encrypted(
    scene: &Scenario,
    task: &Uuid7,
    s3: &S3Server,
    required_paths: &[&str],
    cache_path: &str,
    plaintexts: &[&str],
) {
    let files = load_effective_v2_files(scene, task).await;
    assert_packed_tiers(&files, required_paths, cache_path);
    assert_s3_ciphertext_opaque(s3, plaintexts);
}

async fn load_effective_v2_files(
    scene: &Scenario,
    task: &Uuid7,
) -> BTreeMap<String, (CheckpointTier, CheckpointContent)> {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    let chain: Vec<(Uuid7, i32, String)> = sqlx::query_as(
        "SELECT id, (manifest->>'format_version')::integer, manifest->>'cipher' \
           FROM runner.checkpoints \
          WHERE durable_task_id = $1 AND ready_at IS NOT NULL \
          ORDER BY generation ASC",
    )
    .bind(task)
    .fetch_all(&mut *conn)
    .await
    .expect("committed task checkpoint chain");
    assert!(!chain.is_empty(), "task committed at least one checkpoint");
    let mut files = BTreeMap::new();
    for (checkpoint_id, format_version, cipher) in chain {
        assert_eq!(format_version, 2, "checkpoint uses format version 2");
        assert_eq!(cipher, "aes_256_gcm", "checkpoint uses AES-256-GCM");
        let bodies: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT body FROM runner.checkpoint_pages \
              WHERE checkpoint_id = $1 AND body IS NOT NULL ORDER BY page_number",
        )
        .bind(&checkpoint_id)
        .fetch_all(&mut *conn)
        .await
        .expect("checkpoint manifest pages");
        apply_pages(&mut files, bodies);
    }
    files
}

fn apply_pages(
    files: &mut BTreeMap<String, (CheckpointTier, CheckpointContent)>,
    bodies: Vec<Vec<u8>>,
) {
    for raw in bodies {
        let page: CheckpointPage = serde_json::from_slice(&raw).expect("parse CheckpointPage JSON");
        for entry in page.entries {
            match entry {
                CheckpointEntry::File(file) => {
                    files.insert(file.path.clone(), (file.tier, file.content));
                }
                CheckpointEntry::Remove { path } => {
                    files.remove(&path);
                }
                CheckpointEntry::Directory { .. } | CheckpointEntry::Symlink { .. } => {}
            }
        }
    }
}

fn packed_bundle_id<'a>(
    files: &'a BTreeMap<String, (CheckpointTier, CheckpointContent)>,
    path: &str,
    expected_tier: CheckpointTier,
) -> &'a str {
    let (tier, content) = files.get(path).expect("manifest contains expected file");
    assert_eq!(*tier, expected_tier, "{path} tier mismatch");
    match content {
        CheckpointContent::Packed {
            bundle_object_id, ..
        } => bundle_object_id.as_str(),
        CheckpointContent::Chunked { .. } => {
            assert_eq!(path, "", "{path} must be stored as Packed, not Chunked");
            ""
        }
    }
}

fn assert_packed_tiers(
    files: &BTreeMap<String, (CheckpointTier, CheckpointContent)>,
    required_paths: &[&str],
    cache_path: &str,
) {
    let (first_path, rest) = required_paths
        .split_first()
        .expect("at least one required path");
    let first_bundle = packed_bundle_id(files, first_path, CheckpointTier::Required);
    for path in rest {
        let bundle = packed_bundle_id(files, path, CheckpointTier::Required);
        assert_eq!(
            bundle, first_bundle,
            "small required files pack into one shared 4 MiB bundle"
        );
    }
    let cache_bundle = packed_bundle_id(files, cache_path, CheckpointTier::BuildCache);
    assert_ne!(
        cache_bundle, first_bundle,
        "build_cache files pack into a separate bundle from required files"
    );
}

fn assert_s3_ciphertext_opaque(s3: &S3Server, plaintexts: &[&str]) {
    let objects = s3.snapshot_objects();
    assert!(!objects.is_empty(), "S3 holds encrypted checkpoint objects");
    for (key, bytes) in &objects {
        for needle in plaintexts {
            let found = bytes
                .windows(needle.len())
                .any(|win| win == needle.as_bytes());
            assert!(
                !found,
                "S3 object {key} leaked plaintext snippet {needle:?}"
            );
        }
    }
}

/// Asserts the runner staging root holds zero `.tar` spool files (streaming restore).
pub(super) fn assert_zero_tar_spools(home: &Path) {
    let staging = home.join("staging");
    if !staging.exists() {
        return;
    }
    let mut stack = vec![staging];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read staging dir") {
            let path = entry.expect("staging dir entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                assert_ne!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("tar"),
                    "unexpected tar spool left on host: {}",
                    path.display()
                );
            }
        }
    }
}
