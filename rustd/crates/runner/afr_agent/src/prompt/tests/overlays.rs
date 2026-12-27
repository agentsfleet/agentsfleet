use super::*;

use crate::OverlayOutcome::{Applied, ApplyFailed, StageFailed, Truncated, UnknownRepository};

fn parent() -> RunPayload<'static> {
    let mut run = payload(&[], unbounded());
    run.share_overlays = vec![af_wire::subagent_verb::ShareOverlay {
        child_lane_id: Cow::Borrowed("lane-multi"),
        role: Cow::Borrowed("worker\nrole_marker"),
        branch: Cow::Borrowed("agentsfleet/subagent/branch_marker"),
        checkpoint_id: None,
        diff_patch: Some(Cow::Borrowed("diff --git a/x b/x\n+repo_secret_marker\n")),
    }];
    run
}

#[test]
fn parent_never_infers_patch_success_from_an_incoming_diff() {
    let run = parent();
    let pending = prompt(&run).instructions;
    assert!(pending.contains("no patch applied"));
    assert!(!pending.contains("merged"));
}

#[test]
fn failure_explains_which_patch_can_be_recovered() {
    let run = parent();
    let failed = [vec![
        ApplyFailed {
            path: "repo-a/child.patch".into(),
        },
        StageFailed("repo-b".into()),
        UnknownRepository,
    ]];
    let rendered = Prompt::new(&run, &Seed::default(), true, &failed).instructions;
    assert!(rendered.contains("did not apply cleanly. Inspect repo-a/child.patch"));
    assert!(rendered.contains("Could not stage patch in repo-b"));
    assert!(rendered.contains("Skipped unknown repository."));
    assert!(!rendered.contains("Applied to"));
}

#[test]
fn partial_overlay_shows_only_the_paths_that_were_written() {
    let run = parent();
    let partial = [vec![
        Applied("repo-a".into()),
        Truncated {
            repo: "repo-b".into(),
            path: Some("repo-b/notice.txt".into()),
        },
        Truncated {
            repo: "repo-c".into(),
            path: None,
        },
    ]];
    let rendered = Prompt::new(&run, &Seed::default(), true, &partial).instructions;
    assert!(rendered.contains("Applied to repo-a."));
    assert!(rendered.contains("repo-b/notice.txt"));
    assert_eq!(
        rendered
            .matches("was truncated and was not applied")
            .count(),
        2
    );
    assert_eq!(rendered.matches("See repo-").count(), 1);
    for untrusted in [
        "lane-multi",
        "role_marker",
        "branch_marker",
        "repo_secret_marker",
    ] {
        assert!(!rendered.contains(untrusted));
    }
}
