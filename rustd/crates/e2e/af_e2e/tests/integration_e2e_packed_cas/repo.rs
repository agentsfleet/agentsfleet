//! Local bare Git repository and scripted GitHub PR state for `H1 -> H2`
//! checkout, packed checkpoint restore, and moved-head clean recovery.
#![expect(
    clippy::expect_used,
    reason = "test fixture: local git repo setup must fail loudly"
)]

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;
use tempfile::TempDir;

use crate::definition_code::{git, git_output};

pub(super) const FLEET: &str = "pr-fixer";
pub(super) const REPOSITORY: &str = "example/linkwarden";
pub(super) const REPOSITORY_ID: u64 = 101;
pub(super) const NUMBER: u64 = 101;
pub(super) const BRANCH: &str = "repair";
pub(super) const BASE_BRANCH: &str = "main";

pub(super) const UPSTREAM_H2_PATH: &str = "UPSTREAM_H2.txt";
pub(super) const UPSTREAM_H2_CONTENT: &str = "upstream commit h2 landed while task paused\n";

pub(super) struct Commit {
    pub(super) head: String,
    pub(super) tree: String,
}

pub(super) struct PrRepo {
    _origins: TempDir,
    work: PathBuf,
    served: PathBuf,
    pub(super) origin: String,
    pub(super) h1: Commit,
}

impl PrRepo {
    pub(super) fn create() -> Self {
        let origins = tempfile::tempdir().expect("origins tempdir");
        let work = origins.path().join("work");
        fs::create_dir_all(work.join("src")).expect("work src dir");
        fs::write(work.join("README.md"), "linkwarden base h1\n").expect("write README");
        fs::write(work.join("src/base.rs"), "pub fn base() -> u32 { 1 }\n").expect("write base");
        git(&work, &["init", "--quiet", "--initial-branch", BRANCH]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "--message", "base h1"]);
        let h1 = read_commit(&work);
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
        let origin = format!("file://{}/", origins.path().display());
        Self {
            _origins: origins,
            work,
            served,
            origin,
            h1,
        }
    }

    pub(super) fn target_json(&self, installation: u64) -> String {
        json!({
            "repository": REPOSITORY,
            "repository_id": REPOSITORY_ID,
            "installation_id": installation,
            "number": NUMBER,
            "branch": BRANCH,
            "base": BASE_BRANCH,
            "head": self.h1.head,
            "tree": self.h1.tree,
            "url": format!("https://github.com/{REPOSITORY}/pull/{NUMBER}"),
        })
        .to_string()
    }

    /// Advances the bare origin's `repair` branch from `H1` to a new commit
    /// `H2` containing `UPSTREAM_H2.txt`.
    pub(super) fn advance_to_h2(&self) -> Commit {
        fs::write(self.work.join(UPSTREAM_H2_PATH), UPSTREAM_H2_CONTENT)
            .expect("write upstream h2 file");
        git(&self.work, &["add", UPSTREAM_H2_PATH]);
        git(
            &self.work,
            &["commit", "--quiet", "--message", "upstream h2"],
        );
        let h2 = read_commit(&self.work);
        git(
            &self.work,
            &[
                "push",
                "--quiet",
                &self.served.to_string_lossy(),
                &format!("{BRANCH}:{BRANCH}"),
            ],
        );
        h2
    }
}

fn read_commit(work: &Path) -> Commit {
    Commit {
        head: git_output(work, &["rev-parse", "HEAD"]),
        tree: git_output(work, &["show", "--no-patch", "--format=%T", "HEAD"]),
    }
}
