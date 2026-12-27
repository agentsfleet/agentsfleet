//! Initial repository capture verifies the exact native head on host before
//! streaming into the guest.

use super::*;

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
