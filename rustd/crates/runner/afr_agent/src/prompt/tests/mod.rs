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
    Prompt::new(run, &Seed::default(), sandbox, true)
}

#[test]
fn should_ask_the_events_message_under_the_fixed_text() {
    let prompt = prompt(&payload(&[], unbounded()));

    assert_eq!(prompt.message, "triage the failed run");
    assert!(prompt.instructions.starts_with(&prompt.fixed));
}

#[test]
fn should_render_signed_in_hosts_and_names() {
    use af_wire::run::{McpCapability, SignInSummary, WorkspaceCapabilities};

    let mut run = payload(&[], unbounded());
    run.workspace_capabilities = Some(WorkspaceCapabilities {
        sign_ins: vec![
            SignInSummary {
                name: Cow::Borrowed("grafana"),
                hosts: vec![Cow::Borrowed("randy.grafana.net")],
            },
            SignInSummary {
                name: Cow::Borrowed("GitHub"),
                hosts: vec![
                    Cow::Borrowed("uploads.github.com"),
                    Cow::Borrowed("api.github.com"),
                ],
            },
        ],
        mcp_servers: vec![McpCapability {
            slug: Cow::Borrowed("linear"),
            display_name: Cow::Borrowed("Linear MCP"),
        }],
    });

    let rendered = prompt(&run);

    assert!(rendered.instructions.contains("## Workspace integrations"));
    assert!(
        rendered.instructions.contains(
            "Signed in to: api.github.com (GitHub), randy.grafana.net (grafana), uploads.github.com (GitHub)"
        ),
        "{}",
        rendered.instructions
    );
    assert!(
        rendered
            .instructions
            .contains("MCP servers: Linear MCP (linear)")
    );
    assert!(
        !rendered.instructions.contains(crate::fixture::GITHUB_TOKEN),
        "secret token values must never appear in prompt"
    );
    assert!(
        !rendered.instructions.contains(crate::fixture::API_KEY),
        "provider api key must never appear in prompt"
    );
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
        "## Environment\nWeb search is off. A person can enable it with Allow all in Network."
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
        repair_branch: Some(BRANCH.into()),
    });
    assert!(!prompt(&empty).instructions.contains(REPAIR_HEADING));

    let mut multi = bound(RepositoryAccess::Write, Some(BRANCH));
    multi.policy.repository_binding = Some(RepositoryBinding {
        repositories: vec![REPOSITORY.into(), ELSEWHERE.into()],
        access: RepositoryAccess::Write,
        bases: BTreeMap::from([(REPOSITORY.into(), BASE.into())]),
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
        repair_branch: None,
    });

    assert!(!prompt(&run).instructions.contains("## Workspace"));
}

#[test]
fn tool_guidance_is_conditional_and_mcp_servers_are_never_duplicated() {
    use af_wire::policy::McpServerPolicy;
    use af_wire::run::{McpCapability, WorkspaceCapabilities};

    let mut run = payload(&[], unbounded());
    run.policy.tools = vec![Cow::Borrowed("tool_search"), Cow::Borrowed("memory_recall")];
    run.policy.network_policy.package_manager_domains = true;
    run.policy.mcp_servers = vec![McpServerPolicy {
        slug: Cow::Borrowed("linear"),
        endpoint_url: Cow::Borrowed("https://mcp.linear.app/mcp"),
        auth_kind: Cow::Borrowed("none"),
        secret_name: None,
        auth_header: None,
    }];
    run.workspace_capabilities = Some(WorkspaceCapabilities {
        sign_ins: Vec::new(),
        mcp_servers: vec![McpCapability {
            slug: Cow::Borrowed("linear"),
            display_name: Cow::Borrowed("Linear MCP"),
        }],
    });

    let rendered = prompt(&run).instructions;
    assert!(rendered.contains("## Tool guidance"));
    assert!(rendered.contains("`tool_search`"));
    assert!(rendered.contains("`memory_recall`"));
    assert!(!rendered.contains("Prefer dedicated file, git, and search tools"));
    assert!(rendered.contains("Packages preset only"));
    assert_eq!(rendered.matches("MCP servers:").count(), 1);
    assert!(!rendered.contains("Connected MCP servers"));
}
