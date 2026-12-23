#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use super::tests::{BASE, Fixture, NAME, ORIGINS, OWNER, REPOSITORY, SCOPE, TOKEN, walk};
use super::{Fetched, GitForge as _, GitHub, Mirrors, WAIT_STOPPED, blocking, fetch};
use crate::test_support::git;

#[tokio::test]
async fn the_token_is_written_nowhere() {
    let fixture = Fixture::new();
    let workspace = fixture.workspace("run_1");

    fixture.check_out(&workspace, Some(BASE)).await.unwrap();

    let header = GitHub.authorization_header(TOKEN);
    for file in walk(&fixture.mirror()).into_iter().chain(walk(&workspace)) {
        if file.symlink_metadata().unwrap().is_file() {
            let bytes = fs::read(&file).unwrap();
            for secret in [TOKEN, header.as_str()] {
                assert!(
                    !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                    "{} holds a credential",
                    file.display()
                );
            }
        }
    }
}

#[tokio::test]
async fn a_missing_base_branch_refuses() {
    let fixture = Fixture::new();

    let refused = fixture
        .check_out(&fixture.workspace("run_1"), Some("nope"))
        .await
        .unwrap_err();

    assert_eq!(
        refused.code(),
        af_core::error_code::INTERNAL_OPERATION_FAILED
    );
    let message = refused.to_string();
    assert!(
        message.contains(REPOSITORY) && message.contains("checked out"),
        "{message}"
    );
}

/// With no base to fall back on, a remote whose `HEAD` names no branch has
/// no default branch to check out, and the checkout says so.
#[tokio::test]
async fn a_binding_with_no_base_refuses_a_remote_with_no_default_branch() {
    let fixture = Fixture::new();
    git(&fixture.remote(), &["checkout", "--quiet", "--detach"]);

    let refused = fixture
        .check_out(&fixture.workspace("run_1"), None)
        .await
        .unwrap_err();

    let message = refused.to_string();
    assert!(
        message.contains(REPOSITORY) && message.contains("checked out"),
        "{message}"
    );
    let cause = std::error::Error::source(&refused).map_or_default(ToString::to_string);
    assert_eq!(cause, "the repository's HEAD names no branch");
}

#[tokio::test]
async fn an_unreadable_mirror_is_replaced() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.mirror()).unwrap();
    fs::write(fixture.mirror().join("junk"), "not a repository").unwrap();
    let workspace = fixture.workspace("run_1");

    let fetched = fixture.check_out(&workspace, Some(BASE)).await.unwrap();

    assert_eq!(fetched, Fetched::Cloned);
    assert!(!fixture.mirror().join("junk").exists());
}

#[tokio::test]
async fn an_unreachable_origin_keeps_the_mirror() {
    let fixture = Fixture::new();
    fixture
        .check_out(&fixture.workspace("run_1"), Some(BASE))
        .await
        .unwrap();
    let head = git(&fixture.remote(), &["rev-parse", BASE]);
    fs::rename(fixture.remote(), fixture.root.path().join("gone")).unwrap();

    let refused = fixture
        .check_out(&fixture.workspace("run_2"), Some(BASE))
        .await
        .unwrap_err();

    assert!(refused.to_string().contains("fetched"), "{refused}");
    assert_eq!(git(&fixture.mirror(), &["rev-parse", "origin/main"]), head);
}

#[tokio::test]
async fn an_origin_without_fetch_refspecs_refuses_and_keeps_the_mirror() {
    let fixture = Fixture::new();
    fixture
        .check_out(&fixture.workspace("run_1"), Some(BASE))
        .await
        .unwrap();
    git(
        &fixture.mirror(),
        &["config", "--unset-all", "remote.origin.fetch"],
    );

    let refused = fixture
        .check_out(&fixture.workspace("run_2"), Some(BASE))
        .await
        .unwrap_err();

    assert_eq!(
        refused.code(),
        af_core::error_code::INTERNAL_OPERATION_FAILED
    );
    assert!(
        refused.to_string().contains("could not be fetched"),
        "{refused}"
    );
    assert!(refused.to_string().contains(REPOSITORY), "{refused}");
    let cause = std::error::Error::source(&refused).unwrap().to_string();
    assert!(
        cause.contains("without any configured ref-specs"),
        "{cause}"
    );
    assert_eq!(
        git(&fixture.mirror(), &["rev-parse", "origin/main"]),
        git(&fixture.remote(), &["rev-parse", BASE])
    );
}

#[tokio::test]
async fn a_symlink_with_a_nul_target_refuses_the_checkout() {
    let fixture = Fixture::new();
    let remote = fixture.remote();
    fs::write(remote.join("invalid-target"), b"bad\0target").unwrap();
    let blob = git(&remote, &["hash-object", "-w", "invalid-target"]);
    git(
        &remote,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{blob},broken-link"),
        ],
    );
    git(
        &remote,
        &["commit", "--quiet", "--message", "invalid symlink target"],
    );

    let refused = fixture
        .check_out(&fixture.workspace("run_1"), Some(BASE))
        .await
        .unwrap_err();

    assert_eq!(
        refused.code(),
        af_core::error_code::INTERNAL_OPERATION_FAILED
    );
    assert!(refused.to_string().contains(REPOSITORY), "{refused}");
    assert!(
        refused.to_string().contains("could not be checked out"),
        "{refused}"
    );
    let cause = std::error::Error::source(&refused).unwrap().to_string();
    assert_eq!(cause, "file name contained an unexpected NUL byte");
}

#[tokio::test]
async fn an_interrupt_raises_stop_and_still_waits_for_the_work() {
    let interrupt = CancellationToken::new();
    interrupt.cancel();
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&stop);
    let finished = Arc::new(AtomicBool::new(false));
    let marked = Arc::clone(&finished);

    let work = move || {
        while !seen.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        marked.store(true, Ordering::Relaxed);
        Err("interrupted".into())
    };
    let outcome = tokio::time::timeout(
        Duration::from_secs(10),
        blocking::<()>(&interrupt, &stop, work),
    )
    .await
    .unwrap();

    assert!(outcome.is_err());
    assert!(stop.load(Ordering::Relaxed), "the interrupt raised stop");
    assert!(finished.load(Ordering::Relaxed), "the work was waited for");
}

#[test]
fn the_lock_is_one_per_mirror() {
    let mirrors = Mirrors::new(PathBuf::from("/mirrors"), "https://example.com/");

    let first = mirrors.lock(Path::new("/mirrors/a"));
    let again = mirrors.lock(Path::new("/mirrors/a"));
    let other = mirrors.lock(Path::new("/mirrors/b"));

    assert!(Arc::ptr_eq(&first, &again));
    assert!(!Arc::ptr_eq(&first, &other));
}

#[tokio::test]
async fn a_failed_first_clone_leaves_nothing_a_retry_trips_on() {
    let fixture = Fixture::new();
    let hidden = fixture.root.path().join("hidden");
    fs::rename(fixture.remote(), &hidden).unwrap();

    let refused = fixture
        .check_out(&fixture.workspace("run_1"), Some(BASE))
        .await
        .unwrap_err();
    fs::rename(&hidden, fixture.remote()).unwrap();
    let retried = fixture
        .check_out(&fixture.workspace("run_2"), Some(BASE))
        .await;

    assert!(refused.to_string().contains("fetched"), "{refused}");
    assert_eq!(retried.unwrap(), Fetched::Cloned, "the retry clones whole");
}

/// The stop flag is raised before the clone starts: the one deterministic way
/// to interrupt the library mid-fetch, which the public surface reaches only
/// through a race with the blocking thread.
#[tokio::test]
async fn an_interrupted_clone_leaves_nothing_a_retry_trips_on() {
    let fixture = Fixture::new();
    let url = format!(
        "file://{}/{REPOSITORY}.git",
        fixture.root.path().join(ORIGINS).display()
    );

    let interrupted = fetch::fetch(
        &url,
        &fixture.mirror(),
        "X-Unused: 1",
        None,
        &AtomicBool::new(true),
    );
    let retried = fixture
        .check_out(&fixture.workspace("run_1"), Some(BASE))
        .await;

    assert!(
        interrupted.is_err(),
        "a raised stop ends the fetch: {interrupted:?}"
    );
    assert_eq!(retried.unwrap(), Fetched::Cloned);
}

#[tokio::test]
async fn an_origin_that_is_not_a_url_fails_the_fetch_and_makes_no_mirror() {
    let fixture = Fixture::new();
    let mirrors = Mirrors::new(fixture.root.path().join("bad"), "https://[::1/");
    let workspace = fixture.workspace("run_1");
    let request = super::Request {
        scope: SCOPE,
        checkout: afr_tools::sandbox::Checkout {
            provider: "github",
            origin: None,
            repository: REPOSITORY,
            owner: OWNER,
            name: NAME,
            base: Some(BASE),
        },
        token: TOKEN,
        expected_head: None,
    };

    let refused = mirrors
        .check_out(request, &workspace, &CancellationToken::new())
        .await
        .unwrap_err();

    assert!(
        refused.to_string().contains("could not be fetched"),
        "{refused}"
    );
    assert!(
        std::error::Error::source(&refused).is_some(),
        "the library's reason is kept"
    );
    assert!(
        !fixture
            .root
            .path()
            .join("bad")
            .join(SCOPE)
            .join("github")
            .join(OWNER)
            .join(format!("{NAME}.git"))
            .exists()
    );
}

/// A run stopped while another holds the mirror waits for none of that
/// clone: the interrupt ends the wait, and nothing is fetched.
#[tokio::test]
async fn a_stopped_checkout_waits_for_no_other_run() {
    let fixture = Fixture::new();
    let lock = fixture.mirrors.lock(&fixture.mirror());
    let _held = lock.lock().await;
    let interrupt = CancellationToken::new();
    interrupt.cancel();

    let stopped = tokio::time::timeout(
        Duration::from_secs(5),
        fixture.check_out_under(&fixture.workspace("run_1"), Some(BASE), &interrupt),
    )
    .await
    .unwrap();

    let reason = af_core::error_code::Coded::logged(&stopped.unwrap_err()).reason;
    assert!(reason.contains(WAIT_STOPPED), "{reason}");
    assert!(!fixture.mirror().exists(), "nothing was fetched");
}
