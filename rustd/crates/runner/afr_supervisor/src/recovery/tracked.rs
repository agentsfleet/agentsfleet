//! Guest-isolated Git tracked-file discovery for build-cache classification.
//!
//! Never spawns host `git` against tenant files: runs `git ls-files -z` inside
//! the sandbox with hooks and `file:` transport disabled, falling back to the
//! retained base path list when a mock or non-Git sandbox cannot run `git`.

use std::collections::BTreeSet;
use std::time::Duration;

use af_guest_wire::{Ending, Stream};
use af_wire::durable_task::{DurableTaskContext, DurableTaskTarget};
use afr_engine::Sandbox;
use afr_guest_client::Spawn;

/// Upper bound on guest `git ls-files -z` runtime before falling back.
// limit: FS17
const LS_FILES_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum stdout bytes buffered from guest `git ls-files -z` before falling back.
// limit: FS17
const LS_FILES_MAX_BYTES: usize = 32 * 1024 * 1024;

/// Returns workspace-relative paths tracked by Git inside `sandbox`.
pub(crate) async fn tracked_paths(
    sandbox: &dyn Sandbox,
    task: &DurableTaskContext<'_>,
    base_paths: &[String],
) -> BTreeSet<String> {
    let repo_dir = match &task.target {
        DurableTaskTarget::ExistingPr { repository, .. } => repository.rsplit('/').next(),
        DurableTaskTarget::ApiOnly => None,
    };
    if let Some(dir) = repo_dir
        && let Some(paths) = guest_ls_files(sandbox, Some(dir)).await
    {
        return paths;
    }
    if let Some(paths) = guest_ls_files(sandbox, None).await {
        return paths;
    }
    base_paths
        .iter()
        .filter(|path| !path.split('/').any(|part| part == ".git"))
        .cloned()
        .collect()
}

async fn guest_ls_files(sandbox: &dyn Sandbox, cwd: Option<&str>) -> Option<BTreeSet<String>> {
    let mut spawn = Spawn::program("git")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "protocol.file.allow=never",
            "ls-files",
            "-z",
        ])
        .timeout(LS_FILES_TIMEOUT);
    if let Some(dir) = cwd {
        spawn = spawn.cwd(dir);
    }
    let process = sandbox.agent().spawn(&spawn).await.ok()?;
    let mut stdout = Vec::new();
    let mut overflow = false;
    let ending = process
        .ended(|stream, data| {
            if stream == Stream::Stdout && !overflow {
                if stdout.len().saturating_add(data.len()) > LS_FILES_MAX_BYTES {
                    overflow = true;
                } else {
                    stdout.extend_from_slice(&data);
                }
            }
        })
        .await?;
    if overflow || !matches!(ending, Ending::Exited(0)) {
        return None;
    }
    let mut paths = BTreeSet::new();
    for raw in stdout.split(|byte| *byte == 0) {
        if raw.is_empty() {
            continue;
        }
        let Ok(rel) = std::str::from_utf8(raw) else {
            continue;
        };
        let full = cwd.map_or_else(|| rel.to_owned(), |dir| format!("{dir}/{rel}"));
        paths.insert(full);
    }
    Some(paths)
}
