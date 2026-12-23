//! Initial repository capture verifies the exact native head on host before
//! streaming into the guest.

use super::*;

const CHILD_ROOT: &str = "AFR_GIT_FIXTURE_CHILD_ROOT";

fn checkout_request(head: &str) -> crate::workspace_clone::Request<'_> {
    crate::workspace_clone::Request {
        scope: ID,
        checkout: afr_tools::sandbox::Checkout {
            provider: "github",
            origin: None,
            repository: "acme/widget",
            owner: "acme",
            name: "widget",
            base: Some(test_support::FIXTURE_BRANCH),
        },
        token: "ghs_test",
        expected_head: Some(head),
    }
}

#[tokio::test]
async fn initial_repository_capture_requires_the_exact_fresh_checkout_head() -> Result<()> {
    let root = tempfile::tempdir()?;
    let fixture = Fixture::new(|_| None)?;
    let remote = fixture.rig.origins().join("acme/widget.git");
    test_support::repository(&remote);
    let accepted = test_support::head(&remote, "HEAD");
    let stop = CancellationToken::new();
    let ok_dir = root.path().join("ok");
    std::fs::create_dir(&ok_dir)?;
    fixture
        .rig
        .lessee
        .mirrors
        .check_out(checkout_request(&accepted), &ok_dir, &stop)
        .await?;
    test_support::commit(&remote, "changed.txt", "changed after admission");
    let moved_dir = root.path().join("moved");
    std::fs::create_dir(&moved_dir)?;
    let moved = fixture
        .rig
        .lessee
        .mirrors
        .check_out(checkout_request(&accepted), &moved_dir, &stop)
        .await;
    assert!(matches!(
        moved.as_ref().map_err(crate::Error::kind),
        Err(error::ErrorKind::Config { detail })
            if *detail == "task branch moved before initial capture"
    ));
    let bad_dir = root.path().join("bad");
    std::fs::create_dir(&bad_dir)?;
    let bad_hex = fixture
        .rig
        .lessee
        .mirrors
        .check_out(checkout_request("invalid-head"), &bad_dir, &stop)
        .await;
    assert!(matches!(
        bad_hex.as_ref().map_err(crate::Error::kind),
        Err(error::ErrorKind::Boundary { detail, .. })
            if *detail == "fresh task checkout expected head is invalid"
    ));
    Ok(())
}

#[test]
fn scratch_git_helpers_ignore_inherited_repository_environment() -> Result<()> {
    if let Some(root) = af_core::env::optional(&af_core::env::ProcessEnv, CHILD_ROOT) {
        let root = std::path::PathBuf::from(root.as_ref());
        test_support::repository(&root);
        assert!(root.join(".git").is_dir());
        return Ok(());
    }
    let root = tempfile::tempdir()?;
    let sentinel = root.path().join("sentinel");
    let scratch = root.path().join("scratch");
    test_support::repository(&sentinel);
    let original = test_support::head(&sentinel, "HEAD");
    let index = std::fs::read(sentinel.join(".git/index"))?;
    let output = child_fixture(&scratch, &sentinel)?;
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    assert!(scratch.join(".git/index").is_file());
    assert_eq!(test_support::head(&sentinel, "HEAD"), original);
    assert_eq!(std::fs::read(sentinel.join(".git/index"))?, index);
    assert_eq!(
        std::fs::read(sentinel.join("README.md"))?,
        test_support::FIRST_README.as_bytes()
    );
    Ok(())
}

fn child_fixture(
    scratch: &std::path::Path,
    sentinel: &std::path::Path,
) -> Result<std::process::Output> {
    let (_, module) = module_path!()
        .split_once("::")
        .ok_or_else(|| error::config("fixture test module is missing"))?;
    let name = format!("{module}::scratch_git_helpers_ignore_inherited_repository_environment");
    Ok(std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", &name, "--nocapture"])
        .env(CHILD_ROOT, scratch)
        .env("GIT_DIR", sentinel.join(".git"))
        .env("GIT_WORK_TREE", sentinel)
        .env("GIT_INDEX_FILE", sentinel.join(".git/index"))
        .output()?)
}

#[tokio::test]
async fn an_unborn_repository_cannot_begin_initial_recovery_capture() -> Result<()> {
    let root = tempfile::tempdir()?;
    let fixture = Fixture::new(|_| None)?;
    let remote = fixture.rig.origins().join("acme/widget.git");
    std::fs::create_dir_all(&remote)?;
    test_support::git(&remote, &["init", "--quiet", "--initial-branch=main"]);
    let request = crate::workspace_clone::Request {
        scope: ID,
        checkout: afr_tools::sandbox::Checkout {
            provider: "github",
            origin: None,
            repository: "acme/widget",
            owner: "acme",
            name: "widget",
            base: Some(test_support::FIXTURE_BRANCH),
        },
        token: "ghs_test",
        expected_head: Some(&"a".repeat(40)),
    };
    let result = fixture
        .rig
        .lessee
        .mirrors
        .check_out(request, root.path(), &CancellationToken::new())
        .await;
    assert!(result.is_err(), "unborn checkout was accepted");
    Ok(())
}
