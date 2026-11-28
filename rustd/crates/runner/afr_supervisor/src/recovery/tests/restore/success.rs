use super::*;

#[tokio::test]
async fn restore_verifies_base_and_overlay_before_writing_a_fresh_workspace() -> crate::Result<()> {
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
        toolbox: &toolbox(),
        stop: &CancellationToken::new(),
    }
    .run(Some(lander.landing()))
    .await?;
    assert_eq!(restored.history.expose(), b"");
    assert_eq!(
        restored.retained.paths,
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
        toolbox: &toolbox(),
        stop: &CancellationToken::new(),
    }
    .retained(&base)
    .await?;
    assert_eq!(paths.paths, ["kept"]);
    assert!(paths.blocks.is_empty(), "a base of files names no chunk");
    let requests = crate::test_support::drain(&mut calls);
    assert_eq!(
        requests.iter().map(|call| call.verb).collect::<Vec<_>>(),
        [
            Verb::DurableTaskCheckpointAuthorizations,
            Verb::DurableTaskCheckpointPage
        ]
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
