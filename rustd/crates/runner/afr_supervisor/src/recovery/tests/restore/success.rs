use super::*;
use af_wire::durable_task::CheckpointLink;

/// A chain link's generation, and the page that holds its delta.
const LINK: &str = "019f0000-0000-7000-8000-000000000004";
const LINK_PAGE: &str = "019f0000-0000-7000-8000-000000000005";

#[tokio::test]
async fn restore_verifies_base_and_overlay_before_writing_a_fresh_workspace() -> crate::Result<()> {
    let capture = af_core::test_util::trace::Capture::install();
    let archive = overlay_archive();
    let (plane, mut calls, _) = remote(archive, |_, _| None);
    let lander = Lander::on(&toolbox()).await;
    let identity = id();
    let task = task();
    let restored = Restore {
        plane: &plane,
        transfers: &crate::recovery::Transfers::new()?,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        stop: &CancellationToken::new(),
    }
    .run(Some(lander.landing()))
    .await?;
    let event = capture.only("checkpoint_restore_measured");
    assert_eq!(event.field("run_id"), Some(identity.as_str()));
    assert_eq!(
        event.field("generation"),
        Some(restored.plan.generation.to_string().as_str())
    );
    assert!(event.field("total_ms").is_some());
    assert_eq!(restored.history.expose(), b"");
    assert_eq!(
        restored.base_paths,
        ["deleted", "deleted/old", "repo", "repo/kept"]
    );
    assert_restored_files(lander.workspace())?;
    assert_eq!(restored.plan.pin.resource_version, 2);
    let requests = drain(&mut calls).await;
    let requests_for = |verb| requests.iter().filter(|call| call.verb == verb).count();
    assert_eq!(requests_for(Verb::DurableTaskCheckpointPin), 1);
    assert_eq!(requests_for(Verb::DurableTaskCheckpointPage), 2);
    assert_eq!(
        phases(&requests).last().map(String::as_str),
        Some("restored")
    );
    Ok(())
}

#[tokio::test]
async fn retained_base_inspection_returns_verified_paths_without_restoring_history()
-> crate::Result<()> {
    let mut archive = Archive::saved(vec![empty_file("kept")]);
    archive.plan.mode = CheckpointMode::RetainBase;
    let base = archive.plan.clone();
    let (plane, mut calls, _) = remote(archive, |_, _| None);
    let identity = id();
    let task = task();
    let paths = Restore {
        plane: &plane,
        transfers: &crate::recovery::Transfers::new()?,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        stop: &CancellationToken::new(),
    }
    .base_paths(&base)
    .await?;
    assert_eq!(paths, ["kept"]);
    let requests = crate::test_support::drain(&mut calls);
    assert_eq!(
        requests.iter().map(|call| call.verb).collect::<Vec<_>>(),
        [
            Verb::DurableTaskCheckpointAuthorizations,
            Verb::DurableTaskCheckpointPage,
            Verb::DurableTaskCheckpointPinRelease,
        ],
        "the inspection's reader pin is released when it ends"
    );
    Ok(())
}

fn overlay_archive() -> Archive {
    let base = page(vec![
        CheckpointEntry::Directory {
            path: "deleted".to_owned(),
        },
        empty_file("deleted/old"),
        CheckpointEntry::Directory {
            path: "repo".to_owned(),
        },
        empty_file("repo/kept"),
    ]);
    let mut archive = Archive::saved(vec![
        CheckpointEntry::Remove {
            path: "deleted".to_owned(),
        },
        CheckpointEntry::Symlink {
            path: "repo/alias".to_owned(),
            target: "kept".to_owned(),
        },
        empty_file("repo/new"),
    ]);
    archive.plan.base_page_ids = vec![BASE_PAGE.to_owned()];
    archive.plan.base_manifest_root = Some(root(BASE_PAGE, &base));
    archive.pages.insert(BASE_PAGE.to_owned(), base);
    archive.plan.pin.expires_at = clock::after(clock::now(), Duration::from_secs(1));
    archive
}

fn assert_restored_files(workspace: &std::path::Path) -> crate::Result<()> {
    assert!(!workspace.join("deleted").exists());
    assert_eq!(fs::read(workspace.join("repo/kept"))?, b"");
    assert_eq!(
        fs::read_link(workspace.join("repo/alias"))?.to_str(),
        Some("kept")
    );
    let mode = fs::metadata(workspace.join("repo/new"))?
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111, "an executable lands executable");
    Ok(())
}

/// The retained base, then each chain link, then the plan's own pages lay a
/// tree over one another in that order: a link's removal reaches what the
/// base holds, and the plan's own pages see what the link added.
#[tokio::test]
async fn restore_lays_each_chain_link_over_the_base_before_the_plans_own_pages() -> crate::Result<()>
{
    let mut archive = overlay_archive();
    let link = page(vec![
        CheckpointEntry::Remove {
            path: "repo/kept".to_owned(),
        },
        empty_file("repo/linked"),
    ]);
    archive.plan.chain = vec![CheckpointLink {
        checkpoint_id: LINK.to_owned(),
        page_ids: vec![LINK_PAGE.to_owned()],
        manifest_root: root(LINK_PAGE, &link),
    }];
    archive.pages.insert(LINK_PAGE.to_owned(), link);
    let (plane, mut calls, _) = remote(archive, |_, _| None);
    let lander = Lander::on(&toolbox()).await;
    let identity = id();
    let task = task();

    let restored = Restore {
        plane: &plane,
        transfers: &crate::recovery::Transfers::new()?,
        run: &identity,
        workspace: &identity,
        fence: FENCE,
        task: &task,
        stop: &CancellationToken::new(),
    }
    .run(Some(lander.landing()))
    .await?;

    assert!(
        !lander.workspace().join("repo/kept").exists(),
        "the link removed it"
    );
    assert!(
        lander.workspace().join("repo/linked").exists(),
        "the link added it"
    );
    assert!(
        lander.workspace().join("repo/new").exists(),
        "the plan's own page added it"
    );
    assert!(!lander.workspace().join("deleted").exists());
    assert_eq!(
        restored.base_paths,
        ["deleted", "deleted/old", "repo", "repo/kept"],
        "the paths of the base, not of the chain"
    );
    let requests = drain(&mut calls).await;
    assert_eq!(
        requests
            .iter()
            .filter(|call| call.verb == Verb::DurableTaskCheckpointPage)
            .count(),
        3,
        "the base, the link and the plan's own page"
    );
    Ok(())
}
