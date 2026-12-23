//! Checkout and recovery cross into a workspace the host has no path to,
//! through the guest agent's `import` and `export`, never a path on the host.

#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::Duration;

use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use af_guest_wire::Sizes;
use afr_guest_client::Client;
use afr_tools::sandbox::Checkout;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::Staging;
use crate::error::ErrorKind;
use crate::test_support::{self, FIXTURE_BRANCH, FakeEngine, git, repository};
use crate::workspace_clone::{Mirrors, Request};

const OWNER: &str = "acme";
const NAME: &str = "widget";
const REPOSITORY: &str = "acme/widget";
const SCOPE: &str = "01890a5d-ac96-774b-bcce-b302099a805a";
const TOKEN: &str = "ghs_fixtureTokenNeverWritten";
/// The workspace disk a run is granted by default.
const DISK: u64 = afr_engine::DEFAULT_DISK_BYTES;

/// A request for the fixture repository at its base branch.
const fn request() -> Request<'static> {
    Request {
        scope: SCOPE,
        checkout: Checkout {
            provider: "github",
            origin: None,
            repository: REPOSITORY,
            owner: OWNER,
            name: NAME,
            base: Some(FIXTURE_BRANCH),
        },
        token: TOKEN,
        expected_head: None,
    }
}

/// SHA-256 over every entry under `root` but those named `left_out`, in name
/// order: its path, its kind, its permission bits, and its content or link
/// target. A link's own mode means nothing and is left out.
fn digest(root: &Path, left_out: &str) -> String {
    fn walk(root: &Path, at: &Path, left_out: &str, listing: &mut Vec<u8>) {
        let mut names: Vec<_> = fs::read_dir(root.join(at))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.as_os_str() != left_out)
            .collect();
        names.sort();
        for name in names {
            let path = at.join(name);
            let full = root.join(&path);
            let found = full.symlink_metadata().unwrap();
            listing.extend_from_slice(path.as_os_str().as_encoded_bytes());
            if found.is_symlink() {
                listing.extend_from_slice(b"\0link\0");
                let target = fs::read_link(&full).unwrap();
                listing.extend_from_slice(target.as_os_str().as_encoded_bytes());
            } else {
                let mode = found.permissions().mode() & 0o777;
                listing.extend_from_slice(format!("\0{mode:o}\0").as_bytes());
                if found.is_dir() {
                    walk(root, &path, left_out, listing);
                } else {
                    listing.extend_from_slice(&fs::read(&full).unwrap());
                }
            }
            listing.push(b'\n');
        }
    }
    let mut listing = Vec::new();
    walk(root, Path::new(""), left_out, &mut listing);
    af_core::etag::sha256_hex(&listing)
}

/// How long the guest agent may take to bind its socket.
const BOUND_WITHIN: Duration = Duration::from_secs(1);

/// A sandbox's workspace as the host meets it: a real guest agent serving a
/// directory over a socket, and nothing handed to the host to reach it by.
struct Served {
    id: Uuid7,
    client: Client,
    server: JoinHandle<af_guest_wire::Result<()>>,
}

impl Served {
    /// A fresh workspace under `base`, served.
    async fn start(base: &Path) -> Self {
        let id = afr_engine::fresh_sandbox_id();
        let dir = base.join(id.as_str());
        let workspace = dir.join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let socket = dir.join("agent.sock");
        let server = tokio::spawn({
            let socket = socket.clone();
            async move { afg_agent::bind(&socket)?.serve(&workspace).await }
        });
        let client = Client::connect_within(&socket, BOUND_WITHIN, Sizes::DEFAULT)
            .await
            .unwrap();
        Self { id, client, server }
    }

    const fn id(&self) -> &Uuid7 {
        &self.id
    }

    const fn agent(&self) -> &Client {
        &self.client
    }

    /// Hangs up, which ends the guest agent's session.
    async fn stop(self) {
        drop(self.client);
        self.server.await.unwrap().unwrap();
    }
}

// Value: protects=checkout and checkpoint files cross into the sandbox with no
// host path; fails_when=an import or export drops, reorders or remodes a file,
// or a checkout imports a different tree than the host checkout makes;
#[tokio::test]
async fn test_checkout_fills_a_workspace_the_host_cannot_see() {
    // Short: the guest agent's socket path is capped near a hundred bytes.
    let root = tempfile::Builder::new()
        .prefix("afr")
        .tempdir_in("/tmp")
        .unwrap();
    let origin = root.path().join("origin");
    let remote = origin.join(OWNER).join(format!("{NAME}.git"));
    repository(&remote);
    fs::create_dir(remote.join("bin")).unwrap();
    fs::write(remote.join("bin/crow"), "#!/bin/sh\necho crow\n").unwrap();
    fs::set_permissions(remote.join("bin/crow"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("../README.md", remote.join("bin/readme")).unwrap();
    git(&remote, &["add", "bin"]);
    git(&remote, &["commit", "--quiet", "--message", "tools"]);
    let mirrors = Mirrors::new(
        root.path().join("mirrors"),
        format!("file://{}/", origin.display()),
    );
    let staging = Staging::sweep(&root.path().join("staging")).unwrap();
    let sandboxes = root.path().join("sandboxes");
    let stop = CancellationToken::new();
    let today = root.path().join("today");
    fs::create_dir(&today).unwrap();
    mirrors.check_out(request(), &today, &stop).await.unwrap();

    let first = Served::start(&sandboxes).await;
    let staged = staging.stage(first.id()).unwrap();
    mirrors
        .land(request(), &staged, first.agent(), &stop)
        .await
        .unwrap();
    drop(staged);
    let captured = staging.stage(first.id()).unwrap();
    captured.export(first.agent(), DISK).await.unwrap();
    let second = Served::start(&sandboxes).await;
    captured.import(second.agent(), ".").await.unwrap();
    let restored = staging.stage(second.id()).unwrap();
    restored.export(second.agent(), DISK).await.unwrap();
    first.stop().await;
    second.stop().await;

    let copy = captured.path().join(NAME);
    // Read before git runs in the copy: `status` refreshes its index.
    let (captured_tree, restored_tree) = (digest(captured.path(), ""), digest(restored.path(), ""));
    assert_eq!(
        restored_tree, captured_tree,
        "a restore lands what the capture read, byte for byte"
    );
    assert_eq!(
        digest(&copy, ".git"),
        digest(&today.join(NAME), ".git"),
        "the checkout imports the tree a host checkout makes"
    );
    assert_eq!(
        git(&copy, &["rev-parse", "HEAD"]),
        git(&remote, &["rev-parse", FIXTURE_BRANCH]),
        "the workspace holds the base head"
    );
    assert_eq!(git(&copy, &["status", "--porcelain"]), "", "a clean tree");
    let stage = captured.path().to_owned();
    drop(captured);
    assert!(!stage.exists(), "a stage goes when its step ends");
}

// Value: protects=a guest decides nothing about how much host disk, or host reading, its export takes;
// fails_when=a stream longer than the run's granted disk is spooled or unpacked, or a file
// claiming more than that disk is staged for a capture to read through;
// seam=real guest agent and client over a Unix socket; no_claim=the capture that follows.
#[tokio::test]
async fn test_an_export_past_the_granted_disk_is_refused_and_leaves_nothing() {
    const GRANTED: u64 = 64 * 1024;
    let root = tempfile::Builder::new()
        .prefix("afr")
        .tempdir_in("/tmp")
        .unwrap();
    let staging = Staging::sweep(&root.path().join("staging")).unwrap();
    let served = Served::start(&root.path().join("sandboxes")).await;
    let sandbox = root.path().join("sandboxes").join(served.id().as_str());
    let workspace = sandbox.join("workspace");
    fs::write(workspace.join("small"), b"fits").unwrap();
    let within = staging.stage(served.id()).unwrap();
    within.export(served.agent(), GRANTED).await.unwrap();
    // Each twice the disk it claims to live on: one in bytes the stream
    // carries, one in a hole it does not.
    let dense = |large: &Path| fs::write(large, vec![0xA5; 2 * 64 * 1024]).unwrap();
    let holed = |large: &Path| {
        let file = fs::File::create(large).unwrap();
        file.set_len(2 * GRANTED).unwrap();
    };

    for (kind, plant) in [("dense", &dense as &dyn Fn(&_)), ("holed", &holed)] {
        plant(&workspace.join("large"));
        let staged = staging.stage(served.id()).unwrap();
        let refused = staged.export(served.agent(), GRANTED).await;

        assert_eq!(
            test_support::detail(&refused),
            Some("the workspace's export outgrew the disk the run was granted"),
            "{kind}"
        );
        assert_eq!(
            refused.unwrap_err().code(),
            af_core::error_code::RUN_CHECKPOINT_LIMIT,
            "{kind}"
        );
    }
    served.stop().await;
    assert_eq!(fs::read(within.path().join("small")).unwrap(), b"fits");
    drop(within);
    assert_eq!(
        fs::read_dir(root.path().join("staging")).unwrap().count(),
        0,
        "no spool and no stage outlives its step"
    );
}

/// A stage the host cannot pack is refused as a tree the workspace would not
/// take, and the guest agent is never sent it.
#[tokio::test]
async fn a_stage_that_cannot_be_packed_is_refused_as_a_tree_the_workspace_would_not_take() {
    let root = tempfile::tempdir().unwrap();
    let staging = Staging::sweep(&root.path().join("staging")).unwrap();
    let sandbox = FakeEngine::default().sandbox().await.unwrap();
    let staged = staging.stage(sandbox.id()).unwrap();

    let refused = staged.import(sandbox.agent(), "absent").await;

    assert_eq!(
        test_support::detail(&refused),
        Some("the workspace refused a staged tree")
    );
}

/// A guest agent that cannot serve its workspace fails the export, and the
/// failure says the workspace would not export, not that the export was too
/// large.
#[tokio::test]
async fn an_export_the_guest_agent_cannot_serve_is_refused_as_not_exporting() {
    let root = tempfile::tempdir().unwrap();
    let staging = Staging::sweep(&root.path().join("staging")).unwrap();
    let sandbox = FakeEngine::default().sandbox().await.unwrap();
    let staged = staging.stage(sandbox.id()).unwrap();

    let refused = staged.export(sandbox.agent(), DISK).await;

    assert_eq!(
        test_support::detail(&refused),
        Some("the workspace would not export into its stage")
    );
}

/// A staging root the runner can neither clear nor make is refused with the
/// file system's reason, and the leftover that stopped the clearing is logged.
#[test]
fn a_staging_root_under_a_file_is_refused_and_the_leftover_logged() {
    let capture = Capture::install();
    let blocker = tempfile::NamedTempFile::new().unwrap();

    let refused = Staging::sweep(&blocker.path().join("staging")).unwrap_err();

    assert!(
        matches!(refused.kind(), ErrorKind::Io { .. }),
        "{refused:?}"
    );
    let left = capture.only("staging_sweep_left");
    assert!(
        left.field("reason")
            .is_some_and(|reason| reason.contains("Not a directory")),
        "{left:?}"
    );
}

/// An export carrying a link that would leave the stage is refused as the
/// workspace not exporting: nothing it names is written outside the stage.
#[tokio::test]
async fn an_export_with_a_link_out_of_the_stage_is_refused_as_not_exporting() {
    let root = tempfile::tempdir().unwrap();
    let staging = Staging::sweep(&root.path().join("staging")).unwrap();
    let workspace = root.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    std::os::unix::fs::symlink("../../outside", workspace.join("escape")).unwrap();
    let engine = FakeEngine {
        workspace: Some(workspace),
        ..FakeEngine::default()
    };
    let sandbox = engine.sandbox().await.unwrap();
    let staged = staging.stage(sandbox.id()).unwrap();

    let refused = staged.export(sandbox.agent(), DISK).await;

    assert_eq!(
        test_support::detail(&refused),
        Some("the workspace would not export into its stage")
    );
    assert!(!staged.path().join("escape").exists());
}
