//! A pull request's checkout as a task run finds it: a real repository in a
//! real workspace, reached through the real guest agent served in-process.

use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use afr_guest_client::Client;
use tokio::task::JoinHandle;

/// The checkout's folder: the repository's name in the fixture task's target.
pub(crate) const REPOSITORY: &str = "project";
/// The commit the fixture's submodule stands at, in no repository here.
pub(crate) const SUBMODULE_COMMIT: &str = "1111111111111111111111111111111111111111";
/// How long a suite waits on the guest agent before failing.
const PATIENCE: Duration = Duration::from_secs(20);

/// The checkout, the guest agent over its workspace, and the tree the pull
/// request stands at.
pub(crate) struct Checkout {
    pub(crate) agent: Client,
    pub(crate) root: PathBuf,
    /// The pull request's tree, which every change is read against.
    pub(crate) base: String,
    _server: JoinHandle<af_guest_wire::Result<()>>,
    scratch: tempfile::TempDir,
}

impl Checkout {
    /// A checkout of a tree holding an ordinary file, an executable, a link
    /// and an empty submodule, with nothing changed in it yet.
    pub(crate) async fn start() -> Self {
        let scratch = tempfile::tempdir().expect("a scratch directory");
        let workspace = scratch.path().join("workspace");
        let root = workspace.join(REPOSITORY);
        std::fs::create_dir_all(&root).expect("the checkout's folder");
        let socket = scratch.path().join("agent.sock");
        let server = tokio::spawn({
            let socket = socket.clone();
            async move { afg_agent::serve(&socket, &workspace).await }
        });
        let agent = Client::connect_within(&socket, PATIENCE, af_guest_wire::Sizes::DEFAULT)
            .await
            .expect("the guest agent answers on its socket");
        let mut checkout = Self {
            agent,
            root,
            base: String::new(),
            _server: server,
            scratch,
        };
        checkout.git(&["init", "--quiet"]);
        checkout.write("ordinary.txt", b"before\n");
        checkout.write("script.sh", b"#!/bin/sh\nexit 0\n");
        checkout.executable("script.sh");
        std::os::unix::fs::symlink("ordinary.txt", checkout.root.join("link"))
            .expect("the fixture's link");
        checkout.git(&["add", "--all"]);
        let submodule = format!("160000,{SUBMODULE_COMMIT},module");
        checkout.git(&["update-index", "--add", "--cacheinfo", &submodule]);
        std::fs::create_dir(checkout.root.join("module")).expect("the submodule's folder");
        checkout.rebase();
        checkout
    }

    /// Takes what is staged now as the pull request's tree.
    pub(crate) fn rebase(&mut self) {
        self.base = self.git(&["write-tree"]);
    }

    /// Writes `contents` to `path`, making its folders.
    pub(crate) fn write(&self, path: &str, contents: &[u8]) {
        let path = self.root.join(path);
        std::fs::create_dir_all(path.parent().expect("a file sits in a folder"))
            .expect("the file's folders");
        std::fs::write(path, contents).expect("the fixture's file");
    }

    /// Sets `path`'s executable bit.
    pub(crate) fn executable(&self, path: &str) {
        std::fs::set_permissions(self.root.join(path), std::fs::Permissions::from_mode(0o755))
            .expect("the fixture's mode");
    }

    /// A path outside the workspace.
    pub(crate) fn outside(&self, name: &str) -> PathBuf {
        self.scratch.path().join(name)
    }

    /// What the workspace holds beside the checkout.
    pub(crate) fn beside(&self) -> Vec<String> {
        std::fs::read_dir(self.scratch.path().join("workspace"))
            .expect("the workspace")
            .map(|entry| entry.expect("an entry").file_name().display().to_string())
            .filter(|name| name != REPOSITORY)
            .collect()
    }

    /// Runs `git` in the checkout, as a fleet's command does, and answers its
    /// output, trimmed.
    pub(crate) fn git(&self, args: &[&str]) -> String {
        let mut command = Command::new("git");
        for (name, _value) in std::env::vars_os() {
            if name.as_encoded_bytes().starts_with(b"GIT_") {
                command.env_remove(name);
            }
        }
        let output = command
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(&self.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs([
                ("GIT_AUTHOR_NAME", "fixture"),
                ("GIT_AUTHOR_EMAIL", "fixture@example.com"),
                ("GIT_COMMITTER_NAME", "fixture"),
                ("GIT_COMMITTER_EMAIL", "fixture@example.com"),
            ])
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }
}
