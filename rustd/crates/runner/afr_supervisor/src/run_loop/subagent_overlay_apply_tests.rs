use super::*;

#[tokio::test]
async fn apply_overlay_writes_notice_instead_of_git_apply_for_truncated_overlay() {
    let repos = vec!["repo".to_owned()];
    let notice = format!(
        "{OVERLAY_TRUNCATED_HEADER}\n# Warning: too large\n big.bin | Bin 0 -> 5000000 bytes\n"
    );
    let agent = ScriptedAgent::new(vec![]);
    let overlay = ShareOverlay {
        child_lane_id: Cow::Borrowed("lane-big"),
        role: Cow::Borrowed("worker"),
        branch: Cow::Borrowed("agentsfleet/subagent/lane-big"),
        checkpoint_id: None,
        diff_patch: Some(Cow::Borrowed(&notice)),
    };
    let outcome = |path| {
        vec![OverlayOutcome::Truncated {
            repo: "repo".into(),
            path,
        }]
    };
    assert_eq!(
        apply_overlay(&agent, &repos, &overlay).await,
        outcome(Some(
            "repo/.agentsfleet_overlay_lane-big_truncated.txt".into()
        ))
    );
    let mut refused = ScriptedAgent::new(vec![]);
    refused.fail_write = true;
    assert_eq!(
        apply_overlay(&refused, &repos, &overlay).await,
        outcome(None)
    );
    assert!(
        agent.spawns.lock().unwrap().is_empty(),
        "truncated notice must not be passed to git apply"
    );
    assert_eq!(
        agent.written_paths(),
        vec!["repo/.agentsfleet_overlay_lane-big_truncated.txt"]
    );
}

#[tokio::test]
async fn apply_overlay_rejects_traversal_id_and_deletes_patch_via_agent_api() {
    assert!(is_safe_lane_component("019f-abc_123"));
    assert!(!is_safe_lane_component("../escape"));
    assert!(!is_safe_lane_component(""));

    let repo = vec!["repo".to_owned()];
    let dot = vec![".".to_owned()];

    let unsafe_agent = ScriptedAgent::new(vec![]);
    let bad = ShareOverlay {
        child_lane_id: Cow::Borrowed("../escape"),
        role: Cow::Borrowed("worker"),
        branch: Cow::Borrowed("b"),
        checkpoint_id: None,
        diff_patch: Some(Cow::Borrowed("diff --git a/x b/x\n")),
    };
    assert_eq!(
        apply_overlay(&unsafe_agent, &repo, &bad).await,
        Vec::<OverlayOutcome>::new()
    );
    assert!(unsafe_agent.written.lock().unwrap().is_empty());

    let ok_agent = ScriptedAgent::new(vec![
        (Ending::Exited(0), Vec::new()),
        (Ending::Exited(0), Vec::new()),
    ]);
    let good = ShareOverlay {
        child_lane_id: Cow::Borrowed("lane-1"),
        ..bad
    };
    assert_eq!(
        apply_overlay(&ok_agent, &repo, &good).await,
        vec![OverlayOutcome::Applied("repo".into())]
    );
    assert_eq!(
        ok_agent.written_paths(),
        vec!["repo/.agentsfleet_overlay_lane-1.patch"]
    );
    assert_eq!(
        *ok_agent.deleted.lock().unwrap(),
        vec!["repo/.agentsfleet_overlay_lane-1.patch"]
    );

    let none_patch = ShareOverlay {
        diff_patch: None,
        ..good
    };
    assert_eq!(
        apply_overlay(&ok_agent, &dot, &none_patch).await,
        Vec::<OverlayOutcome>::new()
    );
    assert_eq!(ok_agent.written.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn failed_staging_skips_git_and_conflicts_keep_the_recovery_patch() {
    let dot = vec![".".to_owned()];
    let good = ShareOverlay {
        child_lane_id: Cow::Borrowed("lane-1"),
        role: Cow::Borrowed("worker"),
        branch: Cow::Borrowed("b"),
        checkpoint_id: None,
        diff_patch: Some(Cow::Borrowed("diff --git a/x b/x\n")),
    };
    // Failed write_file logs and returns without spawning git apply.
    let _capture = af_core::test_util::trace::Capture::install();
    let mut write_fail = ScriptedAgent::new(vec![]);
    write_fail.fail_write = true;
    assert_eq!(
        apply_overlay(&write_fail, &dot, &good).await,
        vec![OverlayOutcome::StageFailed(".".into())]
    );
    assert!(write_fail.spawns.lock().unwrap().is_empty());

    // Conflicting git apply retains the patch file instead of deleting it.
    let conflict_agent = ScriptedAgent::new(vec![(Ending::Exited(1), Vec::new())]);
    assert_eq!(
        apply_overlay(&conflict_agent, &dot, &good).await,
        vec![OverlayOutcome::ApplyFailed {
            path: ".agentsfleet_overlay_lane-1.patch".into()
        }]
    );
    assert_eq!(
        conflict_agent.written_paths(),
        vec![".agentsfleet_overlay_lane-1.patch"]
    );
    assert!(conflict_agent.deleted.lock().unwrap().is_empty());

    // Failed git checkout logs warning without panicking.
    let failed_checkout = ScriptedAgent::new(vec![(Ending::Exited(1), Vec::new())]);
    checkout_branch(&failed_checkout, ".", "agentsfleet/subagent/lane-1").await;
    assert_eq!(failed_checkout.spawns.lock().unwrap().len(), 1);
}
