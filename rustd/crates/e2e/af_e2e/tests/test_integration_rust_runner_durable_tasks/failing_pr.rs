//! The pull request a durable task fixes across two hosts: its repository,
//! served over `file://`; the GitHub its daemon publishes to, scripted; the
//! failing check that wakes it; and the loop each host runs it with.
#![cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "KVM entry points run on Linux; helpers stay typechecked on every host"
    )
)]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::fs;
use std::path::Path;

use afd_fleet::test_util::github::{Server, script_head_check, script_publish};
use afr_tools::catalog::FILE_WRITE;
use serde_json::json;

use crate::definition_code::{git, git_output};
use crate::fake_model::{FakeModel, Transcript, call, say};

/// The fleet that runs the task, and the task's title.
pub(super) const FLEET: &str = "pr-fixer";
/// The pull request [`Server`] scripts: `example/linkwarden` number 101, from
/// `repair` into `main`.
pub(super) const REPOSITORY: &str = "example/linkwarden";
pub(super) const REPOSITORY_ID: u64 = 101;
const NUMBER: u64 = 101;
const BRANCH: &str = "repair";
const BASE_BRANCH: &str = "main";
/// The directory the repository is checked out into, in the sandbox's workspace.
const CHECKOUT: &str = "linkwarden";
/// What the base commit holds.
const README: &str = "linkwarden\n";
/// The loop's publication tool (`afr_agent` `loop/publication`).
const PROPOSE_CHANGE: &str = "propose_change";
/// The validation `propose_change` runs between its two snapshots.
const VALIDATION: [&str; 1] = ["true"];
/// The validation's time limit: the most `propose_change` admits.
const VALIDATION_SECONDS: u32 = 600;
/// What a chat run answers the task's stop report with.
const NOTED: &str = "noted";

/// One file a run adds, and what the daemon publishes it as.
pub(super) struct Change {
    path: &'static str,
    content: &'static str,
    /// `content`, standard base64, as the publication carries it.
    base64: &'static str,
}

/// The first host's change.
pub(super) const FIX_ONE: Change = Change {
    path: "fix-one.md",
    content: "fix one\n",
    base64: "Zml4IG9uZQo=",
};
/// The second host's fix, on top of the first.
pub(super) const FIX_TWO: Change = Change {
    path: "fix-two.md",
    content: "fix two\n",
    base64: "Zml4IHR3bwo=",
};

/// A commit and its tree.
struct Commit {
    head: String,
    tree: String,
}

/// A commit a run publishes, and the blob of the file it adds.
struct Published {
    commit: Commit,
    blob: String,
}

/// The pull request's repository: the base the bare origin serves, and the
/// two commits the runs publish on top of it, made with `git` so every object
/// name is the one the sandbox computes.
pub(super) struct PullRequest {
    _origins: tempfile::TempDir,
    /// What a runner fetches the repository from.
    pub(super) origin: String,
    base: Commit,
    one: Published,
    two: Published,
}

impl PullRequest {
    pub(super) fn new() -> Self {
        let origins = tempfile::tempdir().expect("an origins directory");
        let work = origins.path().join("work");
        fs::create_dir_all(&work).expect("a working directory");
        fs::write(work.join("README.md"), README).expect("the README writes");
        git(&work, &["init", "--quiet", "--initial-branch", BRANCH]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "--message", "base"]);
        let base = commit(&work);
        // The grant's base: a chat run checks the repository out at `main`,
        // a task run at the pull request's branch.
        git(&work, &["branch", BASE_BRANCH]);
        let served = origins.path().join(format!("{REPOSITORY}.git"));
        git(
            origins.path(),
            &[
                "clone",
                "--quiet",
                "--bare",
                &work.to_string_lossy(),
                &served.to_string_lossy(),
            ],
        );
        // After the clone: the origin holds only the base, as the branch did
        // before either run published.
        let one = publish(&work, &FIX_ONE);
        let two = publish(&work, &FIX_TWO);
        let origin = format!("file://{}/", origins.path().display());
        Self {
            _origins: origins,
            origin,
            base,
            one,
            two,
        }
    }

    /// The stored target of a task bound to this pull request.
    pub(super) fn target(&self, installation: u64) -> String {
        json!({
            "repository": REPOSITORY, "repository_id": REPOSITORY_ID,
            "installation_id": installation, "number": NUMBER,
            "branch": BRANCH, "base": BASE_BRANCH,
            "head": self.base.head, "tree": self.base.tree,
            "url": format!("https://github.com/{REPOSITORY}/pull/{NUMBER}"),
        })
        .to_string()
    }

    /// The commit the first run publishes.
    pub(super) fn first(&self) -> &str {
        &self.one.commit.head
    }

    /// The commit the second run publishes.
    pub(super) fn second(&self) -> &str {
        &self.two.commit.head
    }

    /// The first commit's tree, and the second's.
    pub(super) fn trees(&self) -> (&str, &str) {
        (&self.one.commit.tree, &self.two.commit.tree)
    }

    /// The base commit.
    pub(super) fn base(&self) -> &str {
        &self.base.head
    }

    /// Every GitHub request run 1 makes, in order: the head check before it
    /// is issued, its publication, then its waiting report's read of the pull
    /// request and its checks, and the same read again in the post-commit
    /// recheck.
    pub(super) fn script_first(&self, server: &Server) {
        script_run(server, &self.base, &self.one, &FIX_ONE);
    }

    /// Every GitHub request run 2 makes, in order, on top of run 1's commit.
    pub(super) fn script_second(&self, server: &Server) {
        script_run(server, &self.one.commit, &self.two, &FIX_TWO);
    }
}

fn script_run(server: &Server, parent: &Commit, published: &Published, change: &Change) {
    script_head_check(server, &parent.head);
    script_publish(
        server,
        &parent.head,
        &parent.tree,
        change.base64,
        &published.blob,
        change.path,
        &published.commit.tree,
        &published.commit.head,
    );
    for _read in ["report", "recheck"] {
        script_pending_check(server, &published.commit.head);
    }
}

/// The pull request open at `head`, whose one check is still running.
fn script_pending_check(server: &Server, head: &str) {
    let repository = json!({"id": REPOSITORY_ID, "full_name": REPOSITORY});
    server.push(json!({
        "fixture_request": {"method": "GET", "path": format!("/repos/{REPOSITORY}/pulls/{NUMBER}")},
        "response": {"number": NUMBER, "state": "open", "merged": false,
            "head": {"sha": head, "ref": BRANCH, "repo": repository},
            "base": {"sha": "0".repeat(40), "ref": BASE_BRANCH, "repo": repository}}
    }));
    server.push(json!({
        "fixture_request": {"method": "GET",
            "path": format!("/repos/{REPOSITORY}/commits/{head}/check-runs?filter=latest&per_page=100")},
        "response": {"total_count": 1, "check_runs": [{"id": 100, "name": "test",
            "app": {"slug": "github-actions"}, "head_sha": head,
            "status": "in_progress", "conclusion": null}]}
    }));
}

/// The commit `work` is at.
fn commit(work: &Path) -> Commit {
    Commit {
        head: git_output(work, &["rev-parse", "HEAD"]),
        tree: git_output(work, &["show", "--no-patch", "--format=%T", "HEAD"]),
    }
}

/// Commits `change` in `work`.
fn publish(work: &Path, change: &Change) -> Published {
    fs::write(work.join(change.path), change.content).expect("the change writes");
    let blob = git_output(work, &["hash-object", change.path]);
    git(work, &["add", change.path]);
    git(work, &["commit", "--quiet", "--message", change.path]);
    Published {
        commit: commit(work),
        blob,
    }
}

/// A host's model: a task run writes `change` and proposes it in one action
/// group; a chat run notes the task's stop report.
pub(super) fn fixer(change: &'static Change) -> (FakeModel, Transcript) {
    FakeModel::deciding(move |asked| {
        if !asked.tools.iter().any(|tool| tool == PROPOSE_CHANGE) {
            return vec![say(NOTED)];
        }
        let path = format!("{CHECKOUT}/{}", change.path);
        vec![
            call(
                &format!("write-{}", change.path),
                FILE_WRITE.name(),
                json!({"path": path, "content": change.content}),
            ),
            call(
                &format!("propose-{}", change.path),
                PROPOSE_CHANGE,
                json!({"validation": VALIDATION, "timeout_seconds": VALIDATION_SECONDS}),
            ),
        ]
    })
}
