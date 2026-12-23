//! Unit coverage for what a child lane inherits, refusals, lineage/context helpers,
//! head refresh backoff edges, and default report-owner trait methods.

#![expect(
    clippy::unwrap_used,
    reason = "test module: panicking on broken setup fails loudly"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::time::Duration;

use af_core::clock;
use af_core::id::Uuid7;
use af_wire::policy::{
    ContextBudget, ExecutionPolicy, NetworkPolicy, RepositoryAccess, RepositoryBinding,
};
use af_wire::subagent_verb::WorkspaceMode;

use super::policy::{build_child_spec, child_tools, narrow_policy};
use super::{LaneLineage, RawSubagentRow, SubagentRefusal, SubagentSpec, context_for_acquired};
use crate::durable_task::{
    DurableTaskFuture, DurableTaskReportOwner, DurableTaskRun, DurableTaskScope,
    HeadRefreshRetryOutcome, PreparedReport, head_refresh_retry_delay,
};
use crate::run::affinity::Fence;
use crate::run::envelope::{Acquired, Kind, Opened};

fn id(suffix: u16) -> Uuid7 {
    Uuid7::parse(&format!("019f0000-0000-7000-8000-{suffix:012x}")).unwrap()
}

/// A fleet policy with a writable repository, an MCP server and `tools`.
fn fleet_policy(tools: &[&'static str]) -> ExecutionPolicy<'static> {
    ExecutionPolicy {
        network_policy: NetworkPolicy::default(),
        tools: tools.iter().map(|&tool| Cow::Borrowed(tool)).collect(),
        secrets_map: None,
        mintable: Vec::new(),
        mcp_servers: vec![af_wire::policy::McpServerPolicy {
            slug: Cow::Borrowed("sentry"),
            endpoint_url: Cow::Borrowed("https://mcp.sentry.dev/mcp"),
            auth_kind: Cow::Borrowed("none"),
            secret_name: None,
            auth_header: None,
        }],
        provider: Cow::Borrowed("openai"),
        inference: None,
        model_context_tokens: 128_000,
        api_key: Cow::Borrowed(""),
        inference_host: Cow::Borrowed("api.openai.com"),
        base_url: None,
        repository_binding: Some(RepositoryBinding {
            repositories: vec![Cow::Borrowed("acme/app")],
            access: RepositoryAccess::Write,
            bases: BTreeMap::new(),
            providers: BTreeMap::new(),
            origins: BTreeMap::new(),
            repair_branch: None,
        }),
        context: ContextBudget {
            tool_window: 8,
            memory_checkpoint_every: 4,
            stage_chunk_threshold: 0.7,
            model: Cow::Borrowed("gpt-4o-mini"),
            context_cap_tokens: 128_000,
        },
    }
}

fn spec(workspace: WorkspaceMode, parent: Option<&SubagentSpec>, depth: u8) -> SubagentSpec {
    build_child_spec(
        &id(8),
        parent,
        Some(&id(9)),
        Some(id(10)),
        None,
        workspace,
        depth,
    )
}

/// A child is offered its parent's tools: nothing is withheld for writing, for
/// MCP or by role. Only the durable-task tools go, and at the depth limit the
/// tools that start another subagent.
#[test]
fn a_child_keeps_its_parents_tools_less_task_tools_and_nesting_at_the_limit() {
    let parent_tools: Vec<String> = [
        "task_start",
        "run_command",
        "file_edit",
        "http_request",
        "memory_store",
        "tool_search",
        "invoke_subagent",
        "send_message",
    ]
    .map(str::to_owned)
    .to_vec();

    let kept: Vec<String> = parent_tools
        .iter()
        .filter(|tool| *tool != "task_start")
        .cloned()
        .collect();
    for workspace in [
        WorkspaceMode::Inherit,
        WorkspaceMode::Share,
        WorkspaceMode::Branch,
    ] {
        let child = SubagentSpec {
            allowed_tools: parent_tools.clone(),
            ..spec(workspace, None, 1)
        };
        let nested = spec(workspace, Some(&child), 1);
        assert_eq!(nested.allowed_tools, kept, "{workspace:?}");
    }
    let at_limit = child_tools(Some(&parent_tools), super::MAX_SUBAGENT_DEPTH);
    assert!(!at_limit.iter().any(|tool| tool == "invoke_subagent"));
    assert!(at_limit.iter().any(|tool| tool == "send_message"));

    // A root lane's child starts from the whole catalogue, notify and MCP search included.
    let from_root = child_tools(None, 1);
    assert!(from_root.iter().any(|tool| tool == "notify"));
    assert!(from_root.iter().any(|tool| tool == "tool_search"));
    assert!(!from_root.iter().any(|tool| tool == "task_start"));
}

/// `inherit` reads the connected repository and cannot push; so does every
/// child below one. `share` and `branch` under a writing parent keep write
/// access. MCP servers are the fleet's in every mode.
#[test]
fn only_an_inherit_child_and_its_descendants_lose_repository_write() {
    let inherit = spec(WorkspaceMode::Inherit, None, 1);
    let share = spec(WorkspaceMode::Share, None, 1);
    let below_inherit = spec(WorkspaceMode::Branch, Some(&inherit), 2);
    let below_share = spec(WorkspaceMode::Branch, Some(&share), 2);
    assert_eq!(
        share.share_branch,
        Some(format!("agentsfleet/subagent/{}", id(8)))
    );
    assert_eq!(
        below_share.parent_checkpoint_id, None,
        "branch starts its own lineage"
    );

    for (child, access) in [
        (&inherit, RepositoryAccess::Read),
        (&below_inherit, RepositoryAccess::Read),
        (&share, RepositoryAccess::Write),
        (&below_share, RepositoryAccess::Write),
    ] {
        let mut policy = fleet_policy(&["file_edit", "tool_search", "not_in_catalogue"]);
        policy.repository_binding.as_mut().unwrap().repair_branch =
            Some(Cow::Borrowed("agentsfleet/repair-1"));
        narrow_policy(&mut policy, child);
        let binding = policy.repository_binding.as_ref().unwrap();
        assert_eq!(binding.access, access);
        assert_eq!(
            binding.repair_branch.is_some(),
            access == RepositoryAccess::Write
        );
        assert_eq!(policy.mcp_servers.len(), 1);
        let kept: Vec<&str> = policy.tools.iter().map(AsRef::as_ref).collect();
        assert_eq!(kept, ["file_edit", "tool_search"]);
    }
}

#[test]
fn refusal_variants_lineage_row_fallbacks_and_head_refresh_delay_cap() {
    // Every SubagentRefusal variant maps code, detail, and Display cleanly.
    for reason in [
        SubagentRefusal::DepthCapReached,
        SubagentRefusal::OpenCapReached,
        SubagentRefusal::RoleExists,
        SubagentRefusal::ModelDenied,
        SubagentRefusal::UnknownRole,
        SubagentRefusal::LaneNotFound,
        SubagentRefusal::LaneCancelled,
    ] {
        assert!(reason.code().as_str().starts_with("UZ-"));
        assert_ne!(reason.to_string(), "");
    }

    let spec = SubagentSpec {
        system_prompt: Some("verify".to_owned()),
        ..spec(WorkspaceMode::Share, None, 1)
    };
    let lineage = LaneLineage {
        id: id(1),
        root_thread_id: id(2),
        root_lane_type: "chat".to_owned(),
        depth: 1,
        parent_thread_id: Some(id(2)),
        fleet_id: id(3),
        workspace_id: id(4),
        role_name: None,
        workspace_mode: None,
        subagent_spec: Some(sqlx::types::Json(spec.clone())),
    };
    assert_eq!(lineage.root_durable_task_id(), Some(id(10)));

    let now = clock::now();
    let row = RawSubagentRow {
        id: id(5),
        parent_thread_id: None,
        role_name: None,
        model_override: None,
        workspace_mode: None,
        status: "idle".to_owned(),
        created_at: now,
        updated_at: now,
    }
    .into_row();
    assert_eq!(row.parent_lane_id, id(5));
    assert_eq!(row.role, "subagent");

    let acq = Acquired {
        predecessor_run_id: None,
        lane_id: id(6),
        lane_type: af_core::lane::lane_type::SUBAGENT.to_owned(),
        parent_lane_id: Some(id(2)),
        role_name: None,
        model_override: None,
        workspace_mode: Some("share".to_owned()),
        subagent_spec: Some(spec),
        fleet_id: id(3),
        durable_task_id: None,
        fence: Fence::from_i64(1),
        held_until: now,
        kind: Kind::Fresh,
        turn_id: id(7),
        actor: "subagent".to_owned(),
        event_type: "subagent_msg".to_owned(),
        request_json: "{}".to_owned(),
        workspace_id: id(4),
        turn_created_at: now,
        resume_park: false,
        redelivered: false,
        earlier_runs: 0,
        opened: Opened::unread(id(4), id(1)),
    };
    let ctx = context_for_acquired(&acq).unwrap();
    assert_eq!(ctx.role.as_ref(), "subagent");
    assert_eq!(ctx.system_prompt.as_deref(), Some("verify"));
    assert_eq!(ctx.parent_checkpoint_id.as_deref(), Some(id(9).as_str()));

    // Overflow & ceiling edges in head_refresh_retry_delay.
    assert_eq!(head_refresh_retry_delay(10), Duration::from_secs(60));
    assert_eq!(head_refresh_retry_delay(64), Duration::from_secs(60));
}

#[tokio::test]
async fn default_report_owner_schedule_head_refresh_retry_returns_skipped() {
    #[derive(Debug)]
    struct MinimalOwner;
    impl DurableTaskReportOwner for MinimalOwner {
        fn prepare_report<'a>(
            &'a self,
            _run: DurableTaskRun<'a>,
            _input: &'a af_wire::report::ReportRequest<'a>,
        ) -> DurableTaskFuture<'a, Option<PreparedReport>> {
            Box::pin(async { Ok(None) })
        }
    }
    let owner = MinimalOwner;
    let scope = DurableTaskScope {
        workspace_id: id(1),
        fleet_id: id(2),
    };
    let res = owner
        .schedule_head_refresh_retry(scope, id(3), clock::now())
        .await
        .unwrap();
    assert_eq!(res, HeadRefreshRetryOutcome::Skipped);

    // Exhaustion tree cancel and best-effort bus publishers degrade cleanly when offline (`overlays.rs:152`, `kill.rs:290-292`, `tail.rs:51-52`).
    let _capture = af_core::test_util::trace::Capture::install();
    let offline_runs = crate::run::Runs::new(
        afd_db::test_util::unreachable_db(),
        afd_bus::test_util::unreachable(),
        af_crypto::entropy::Entropy::new(),
    );
    offline_runs.cancel_lane_tree_on_exhaustion(&id(4)).await;
    super::kill::publish_cancels(
        &offline_runs,
        &[super::CancelTarget {
            runner_id: id(1),
            run_id: id(2),
        }],
    )
    .await;
    super::tail::publish_settled(
        &offline_runs,
        &super::SettleTail {
            fleet_id: id(1),
            turn_id: id(2),
            parent_lane_id: id(3),
            child_lane_id: id(4),
            role: "offline".to_owned(),
            workspace_mode: "inherit".to_owned(),
            status: "cancelled".to_owned(),
        },
    )
    .await;
}
