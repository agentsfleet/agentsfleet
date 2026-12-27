use std::borrow::Cow;
use std::collections::BTreeMap;

use af_wire::policy::{HttpEgress, RepositoryAccess, RepositoryBinding};
use af_wire::run::RunPayload;

use afr_memory::Seed;
use afr_tools::Runtime;
use afr_tools::catalog::{FILE_READ, GIT, HTTP_REQUEST, published};

use super::{Prompt, with_browser_line};
use crate::fixture::{payload, unbounded};

mod pinned;
mod sign_in;
mod tasks;

#[test]
fn harness_tag_matches_wire_constant() {
    assert_eq!(guffbolt::HARNESS_TAG, af_wire::context::HARNESS_TAG);
}

#[test]
fn browser_availability_adds_an_environment_section_to_custom_instructions() {
    assert_eq!(
        with_browser_line("Review the release.", false),
        "Review the release.\n\n## Environment\nNo browser is available for this turn."
    );
}

/// The bound repository, as the `ci-repairer` fixture names it.
const REPOSITORY: &str = "agentsfleet/linkwarden";
/// A repository the binding does not name.
const ELSEWHERE: &str = "agentsfleet/elsewhere";
/// The branch the daemon named for this run.
const BRANCH: &str = "agentsfleet-repair/run-41";
/// The binding's base.
const BASE: &str = "dev";
/// The heading a write-bound run's system prompt carries.
const REPAIR_HEADING: &str = "## Trusted repair context";

/// A run bound to [`REPOSITORY`] with `access` and optional `repair_branch`.
fn bound(access: RepositoryAccess, repair_branch: Option<&'static str>) -> RunPayload<'static> {
    let mut run = payload(&[], unbounded());
    run.policy.repository_binding = Some(RepositoryBinding {
        repositories: vec![REPOSITORY.into()],
        access,
        bases: BTreeMap::from([(REPOSITORY.into(), BASE.into())]),
        providers: BTreeMap::new(),
        origins: BTreeMap::new(),
        repair_branch: repair_branch.map(Cow::Borrowed),
    });
    run
}

/// The prompt for `run`, whose memory load carried nothing.
fn prompt(run: &RunPayload<'_>) -> Prompt {
    let sandbox = run
        .policy
        .tools
        .iter()
        .any(|tool| published(tool).is_some_and(|entry| entry.runtime() == Runtime::Sandbox));
    Prompt::new(run, &Seed::default(), sandbox)
}

#[test]
fn should_ask_the_events_message_under_the_fixed_text() {
    let prompt = prompt(&payload(&[], unbounded()));

    assert_eq!(prompt.message, "triage the failed run");
    assert!(prompt.instructions.starts_with(&prompt.fixed));
}

#[test]
fn a_runs_prompt_carries_the_turns_date_outside_the_digest() -> Result<(), jiff::Error> {
    let mut run = payload(&[], unbounded());
    run.event.created_at = "2026-11-26T09:00:00Z".parse()?;
    let today = prompt(&run);
    assert!(
        today
            .instructions
            .ends_with("Today is Thursday, November 26, 2026 (UTC).")
    );
    run.event.created_at = "2026-11-27T00:00:00Z".parse()?;
    let tomorrow = prompt(&run);
    assert!(
        tomorrow
            .instructions
            .ends_with("Today is Friday, November 27, 2026 (UTC).")
    );
    assert_eq!(today.fixed, tomorrow.fixed);
    assert!(!today.fixed.contains("Today is"));
    Ok(())
}

#[test]
fn a_private_fleets_prompt_says_search_is_off() {
    let mut run = payload(&[], unbounded());
    run.policy.network_policy.http_egress = HttpEgress::Restricted;
    let restricted = prompt(&run);
    assert!(restricted.instructions.contains(
        "## Environment\nWeb search is off. A person can turn on Public internet in Network."
    ));
    run.policy.network_policy.http_egress = HttpEgress::Public;
    let public = prompt(&run);
    assert!(
        public
            .instructions
            .contains("## Environment\nNetwork policy allows public web search.")
    );
    assert!(!public.instructions.contains("Web search is off"));
}

#[test]
fn a_run_with_a_sandbox_is_told_where_commands_run() {
    let shell = "The working directory is /workspace. Shell commands run through sh -c.";
    assert!(prompt(&offering(GIT.name())).instructions.contains(shell));
    assert!(
        !prompt(&offering(HTTP_REQUEST.name()))
            .instructions
            .contains(shell)
    );
}

// Prompt names document converters only when a sandbox is active.
#[test]
fn attached_files_prompt_names_converters_when_sandbox_is_on() {
    let with_sandbox = prompt(&offering(GIT.name())).instructions;
    let without_sandbox = prompt(&offering(HTTP_REQUEST.name())).instructions;
    for tool in ["pdftotext", "pdftoppm", "pandoc"] {
        assert!(with_sandbox.contains(tool), "{tool}: {with_sandbox}");
        assert!(!without_sandbox.contains(tool), "{tool}: {without_sandbox}");
    }
}

#[test]
fn screenshot_delivery_guidance_only_applies_to_sandbox_chat_runs() {
    let marker = "[screenshot.png](/workspace/screenshot.png)";
    assert!(prompt(&offering(GIT.name())).instructions.contains(marker));
    assert!(
        !prompt(&offering(HTTP_REQUEST.name()))
            .instructions
            .contains(marker)
    );

    let mut task_run = offering(GIT.name());
    task_run.durable_task = Some(crate::engine::recovery_tests::task());
    assert!(!prompt(&task_run).instructions.contains(marker));

    let mut subagent_run = offering(GIT.name());
    subagent_run.subagent = Some(af_wire::subagent_verb::SubagentContext {
        lane_id: Cow::Borrowed("lane-child"),
        parent_lane_id: Cow::Borrowed("lane-parent"),
        role: Cow::Borrowed("Checker"),
        workspace_mode: af_wire::subagent_verb::WorkspaceMode::Inherit,
        system_prompt: None,
        parent_checkpoint_id: None,
        share_branch: None,
    });
    assert!(!prompt(&subagent_run).instructions.contains(marker));
}

// Value: protects=scheduled or idle-resumed turns running in a fresh unparked
// sandbox are explicitly told /workspace starts empty; fails_when=fresh_sandbox
// notice is omitted on cold cron/history turns or leaked onto warm parked turns;
// why_new=prior environment tests only covered empty-history first chat turns;
// seam=Prompt::new on Cron and resumed-park sandbox payloads.
#[test]
fn fresh_sandbox_notice_appears_on_cold_cron_and_not_when_park_resumed() {
    let marker = "A fresh sandbox was mounted for this turn; /workspace starts empty";
    let mut cold_cron = offering(GIT.name());
    cold_cron.event.event_type = af_wire::turn::TurnKind::Cron;
    cold_cron.resume_park = false;
    assert!(prompt(&cold_cron).instructions.contains(marker));

    let mut warm_cron = cold_cron;
    warm_cron.resume_park = true;
    assert!(!prompt(&warm_cron).instructions.contains(marker));
}

#[test]
fn should_ask_the_whole_request_when_it_carries_no_message_string() {
    for request in [
        "not json",
        "{\"message\": 7}",
        "{\"other\": \"x\"}",
        "[\"message\"]",
    ] {
        let mut run = payload(&[], unbounded());
        run.event.request_json = Cow::Borrowed(request);

        assert_eq!(prompt(&run).message, request);
    }
}

#[test]
fn should_render_repair_context_from_repository_binding() {
    let written = prompt(&bound(RepositoryAccess::Write, Some(BRANCH)));
    assert!(written.instructions.contains(
        "## Trusted repair context\n\
         repository: agentsfleet/linkwarden\nrepair branch: agentsfleet-repair/run-41\n\
         trusted base: dev"
    ));

    let read = prompt(&bound(RepositoryAccess::Read, Some(BRANCH)));
    assert!(!read.instructions.contains(REPAIR_HEADING));
}

#[test]
fn should_render_no_repair_context_without_a_repair_branch() {
    for branch in [None, Some("")] {
        let prompt = prompt(&bound(RepositoryAccess::Write, branch));
        assert!(!prompt.instructions.contains(REPAIR_HEADING));
    }
}

/// Multi-repository write bindings render trusted repair context for every
/// bound repository with each repository's own base (or its default branch
/// when none is pinned); an empty repository list renders none.
#[test]
fn should_render_repair_context_across_multiple_repositories_and_default_bases() {
    let mut empty = bound(RepositoryAccess::Write, Some(BRANCH));
    empty.policy.repository_binding = Some(RepositoryBinding {
        repositories: Vec::new(),
        access: RepositoryAccess::Write,
        bases: BTreeMap::new(),
        providers: BTreeMap::new(),
        origins: BTreeMap::new(),
        repair_branch: Some(BRANCH.into()),
    });
    assert!(!prompt(&empty).instructions.contains(REPAIR_HEADING));

    let mut multi = bound(RepositoryAccess::Write, Some(BRANCH));
    multi.policy.repository_binding = Some(RepositoryBinding {
        repositories: vec![REPOSITORY.into(), ELSEWHERE.into()],
        access: RepositoryAccess::Write,
        bases: BTreeMap::from([(REPOSITORY.into(), BASE.into())]),
        providers: BTreeMap::new(),
        origins: BTreeMap::new(),
        repair_branch: Some(BRANCH.into()),
    });
    let rendered = prompt(&multi);
    assert!(
        rendered.instructions.contains(
            "## Trusted repair context\n\
             repository: agentsfleet/linkwarden\nrepair branch: agentsfleet-repair/run-41\n\
             trusted base: dev\n\
             repository: agentsfleet/elsewhere\nrepair branch: agentsfleet-repair/run-41\n\
             trusted base: its default branch"
        ),
        "{}",
        rendered.instructions
    );
}

/// A run offering `tool`, bound to [`REPOSITORY`] for reading.
fn offering(tool: &str) -> RunPayload<'static> {
    let mut run = bound(RepositoryAccess::Read, None);
    run.policy.tools = vec![tool.to_owned().into()];
    run
}

#[test]
fn should_name_where_each_repository_is_checked_out_when_a_tool_runs_processes() {
    let prompt = prompt(&offering(GIT.name()));

    assert!(
        prompt.instructions.contains(
            "\n\n## Workspace\nagentsfleet/linkwarden is checked out at ./linkwarden on dev, \
             with origin set"
        ),
        "{}",
        prompt.instructions
    );
}

/// A binding with no base for a repository lets the supervisor check out the
/// remote's default branch, and the prompt says so rather than naming an empty
/// branch.
#[test]
fn should_name_the_default_branch_for_a_binding_with_no_base() {
    let mut run = offering(GIT.name());
    run.policy.repository_binding = Some(RepositoryBinding {
        repositories: vec![REPOSITORY.into()],
        access: RepositoryAccess::Read,
        bases: BTreeMap::new(),
        providers: BTreeMap::new(),
        origins: BTreeMap::new(),
        repair_branch: None,
    });

    let prompt = prompt(&run);

    assert!(
        prompt.instructions.contains(
            "\n\n## Workspace\nagentsfleet/linkwarden is checked out at ./linkwarden on its \
             default branch, with origin set"
        ),
        "{}",
        prompt.instructions
    );
}

/// A run of file tools alone works in the workspace too, so it is told
/// where the repository is; one with no tool in the sandbox is not.
#[test]
fn should_name_the_checkout_for_any_sandbox_tool_and_none_without_one() {
    let file_tools = prompt(&offering(FILE_READ.name()));
    let supervisor_only = prompt(&offering(HTTP_REQUEST.name()));

    assert!(file_tools.instructions.contains("## Workspace"));
    assert!(!supervisor_only.instructions.contains("## Workspace"));
}

#[test]
fn should_name_no_checkout_for_a_binding_that_does_not_parse() {
    let mut run = offering(GIT.name());
    run.policy.repository_binding = Some(RepositoryBinding {
        repositories: vec!["../escape".into()],
        access: RepositoryAccess::Read,
        bases: BTreeMap::from([("../escape".into(), BASE.into())]),
        providers: BTreeMap::new(),
        origins: BTreeMap::new(),
        repair_branch: None,
    });

    assert!(!prompt(&run).instructions.contains("## Workspace"));
}

#[test]
fn overlay_prompt_does_not_false_positive_on_diff_body_mentioning_truncated_marker() {
    let mut run = payload(&[], unbounded());
    run.share_overlays = vec![af_wire::subagent_verb::ShareOverlay {
        child_lane_id: Cow::Borrowed("lane-normal"),
        role: Cow::Borrowed("worker"),
        branch: Cow::Borrowed("agentsfleet/subagent/lane-normal"),
        checkpoint_id: None,
        diff_patch: Some(Cow::Borrowed(
            "diff --git a/src/prompt.rs b/src/prompt.rs\n\
             --- a/src/prompt.rs\n\
             +++ b/src/prompt.rs\n\
             @@ -1 +1,2 @@\n\
              fn f() {}\n\
             +const MARKER: &str = \"# AGENTSFLEET_OVERLAY_TRUNCATED\";\n",
        )),
    }];
    let rendered = prompt(&run).instructions;
    assert!(
        rendered.contains("- worker (lane-normal) from branch agentsfleet/subagent/lane-normal"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("WARNING — diff exceeded"),
        "normal diff mentioning marker must not be flagged as truncated: {rendered}"
    );
}

#[test]
fn multi_repo_overlay_prompt_embeds_only_truncated_repos_notice() {
    let mut run = payload(&[], unbounded());
    let multi = "\
# AGENTSFLEET_OVERLAY_REPO repo-a\n\
diff --git a/a.rs b/a.rs\n\
--- a/a.rs\n\
+++ b/a.rs\n\
@@ -1 +1,2 @@\n\
 fn existing() {}\n\
+fn repo_a_secret_marker() {}\n\
+const NOTE: &str = \"# AGENTSFLEET_OVERLAY_TRUNCATED\";\n\
# AGENTSFLEET_OVERLAY_REPO repo-b\n\
# AGENTSFLEET_OVERLAY_TRUNCATED\n\
# Warning: diff for 'repo-b' exceeded the 4194304-byte inline overlay limit and was not applied automatically.\n\
# Summary (git diff --cached --stat):\n\
 big.bin | Bin 0 -> 5000000 bytes\n";
    run.share_overlays = vec![af_wire::subagent_verb::ShareOverlay {
        child_lane_id: Cow::Borrowed("lane-multi"),
        role: Cow::Borrowed("worker"),
        branch: Cow::Borrowed("agentsfleet/subagent/lane-multi"),
        checkpoint_id: None,
        diff_patch: Some(Cow::Borrowed(multi)),
    }];
    let rendered = prompt(&run).instructions;
    assert!(rendered.contains("applied for: repo-a"), "{rendered}");
    assert!(rendered.contains("(repo `repo-b`): WARNING"), "{rendered}");
    assert!(
        rendered.contains("repo-b/.agentsfleet_overlay_lane-multi_truncated.txt"),
        "{rendered}"
    );
    assert!(rendered.contains("big.bin"), "{rendered}");
    assert!(
        !rendered.contains("repo_a_secret_marker"),
        "repo-a unified diff must never be embedded as repo-b's truncation notice: {rendered}"
    );
}
