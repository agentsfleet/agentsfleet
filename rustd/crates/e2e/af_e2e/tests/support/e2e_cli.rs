//! Shared once-per-process builder for the `agentsfleet` CLI used by E2E suites.
#![expect(
    clippy::expect_used,
    reason = "test support: built CLI preconditions fail loudly"
)]

use std::path::{Path, PathBuf};

use af_core::env::{EnvSource as _, ProcessEnv};
use tokio::sync::OnceCell;

static BUILT_CLI: OnceCell<(PathBuf, PathBuf)> = OnceCell::const_new();

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .expect("resolve repository root")
}

fn find_bun() -> PathBuf {
    if let Some(home) = ProcessEnv.get("HOME") {
        let candidate = PathBuf::from(home).join(".bun/bin/bun");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("bun")
}

/// Ensures `cli/node_modules` is installed and `cli/dist/bin/agentsfleet.js` is built,
/// serializing concurrent E2E suites inside the aggregated test binary.
pub(crate) async fn ensure_built_cli() -> &'static (PathBuf, PathBuf) {
    BUILT_CLI
        .get_or_init(async || {
            let cli_dir = repo_root().join("cli");
            let bun = find_bun();
            let entry = cli_dir.join("dist/bin/agentsfleet.js");
            let has_deps = cli_dir.join("node_modules/effect").exists();
            if !has_deps {
                let out = tokio::process::Command::new(&bun)
                    .args(["install", "--frozen-lockfile"])
                    .current_dir(&cli_dir)
                    .output()
                    .await
                    .expect("bun install runs in cli/");
                assert!(
                    out.status.success(),
                    "bun install --frozen-lockfile failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            if !entry.is_file() || !has_deps {
                let out = tokio::process::Command::new(&bun)
                    .args(["run", "build"])
                    .current_dir(&cli_dir)
                    .output()
                    .await
                    .expect("bun run build runs in cli/");
                assert!(
                    out.status.success(),
                    "bun run build failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            assert!(
                entry.is_file(),
                "built CLI entrypoint exists at {}",
                entry.display()
            );
            (bun, entry)
        })
        .await
}
