//! Unit coverage for subagent role policies, refusals, lineage/context helpers,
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

use super::policy::{BUILTIN_VERIFIER, builtin_role, intersect_tools, narrow_policy};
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

#[test]
fn verifier_builtin_intersect_narrow_refusals_and_row_helpers() {
    let verifier = builtin_role(BUILTIN_VERIFIER).unwrap();
    assert!(!verifier.write_tools);
    assert_eq!(verifier.type_name, BUILTIN_VERIFIER);

    // Intersect drops task tools, drops write tools on Inherit, keeps verifier exec on Share.
    let parent_tools = vec![
        "task_start".to_owned(),
        "run_command".to_owned(),
        "file_edit".to_owned(),
        "send_message".to_owned(),
    ];
    let on_inherit = intersect_tools(Some(&parent_tools), &verifier, WorkspaceMode::Inherit, 1);
    assert!(!on_inherit.iter().any(|t| t == "task_start"));
    assert!(!on_inherit.iter().any(|t| t == "run_command"));

    let on_share = intersect_tools(Some(&parent_tools), &verifier, WorkspaceMode::Share, 1);
    assert!(on_share.iter().any(|t| t == "run_command"));
    assert!(!on_share.iter().any(|t| t == "file_edit"));

    // narrow_policy forces Read repo access, removes mcp__ tools, and retains
    // send_message only when both parent policy and spec allow it.
    let mut policy = ExecutionPolicy {
        network_policy: NetworkPolicy::default(),
        tools: vec![
            Cow::Borrowed("mcp__slack"),
            Cow::Borrowed("tool_search"),
            Cow::Borrowed("read_file"),
            Cow::Borrowed("send_message"),
        ],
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
            repair_branch: None,
        }),
        context: ContextBudget {
            tool_window: 8,
            memory_checkpoint_every: 4,
            stage_chunk_threshold: 0.7,
            model: Cow::Borrowed("gpt-4o-mini"),
            context_cap_tokens: 128_000,
        },
    };
    let spec = SubagentSpec {
        type_name: BUILTIN_VERIFIER.to_owned(),
        system_prompt: "verify".to_owned(),
        allowed_tools: vec!["read_file".to_owned(), "send_message".to_owned()],
        write_tools: false,
        mcp_tools: false,
        subagent_tools: false,
        parent_checkpoint_id: Some(id(9)),
        share_branch: None,
        root_durable_task_id: Some(id(10)),
    };
    narrow_policy(&mut policy, &spec);
    assert!(policy.tools.iter().any(|t| t.as_ref() == "send_message"));
    assert!(!policy.tools.iter().any(|t| t.as_ref() == "mcp__slack"));
    assert!(!policy.tools.iter().any(|t| t.as_ref() == "tool_search"));
    assert_eq!(
        policy.mcp_servers,
        [] as [af_wire::policy::McpServerPolicy<'_>; 0]
    );
    assert_eq!(
        policy.repository_binding.as_ref().unwrap().access,
        RepositoryAccess::Read
    );
}

#[test]
fn should_strip_mcp_tools_for_unprivileged_subagent() {
    let mut policy = ExecutionPolicy {
        network_policy: NetworkPolicy::default(),
        tools: vec![
            Cow::Borrowed("file_read"),
            Cow::Borrowed("tool_search"),
            Cow::Borrowed("mcp__linear__list_issues"),
        ],
        secrets_map: None,
        mintable: Vec::new(),
        mcp_servers: vec![af_wire::policy::McpServerPolicy {
            slug: Cow::Borrowed("linear"),
            endpoint_url: Cow::Borrowed("https://mcp.linear.app/mcp"),
            auth_kind: Cow::Borrowed("bearer_secret"),
            secret_name: Some(Cow::Borrowed("linear-token")),
            auth_header: None,
        }],
        provider: Cow::Borrowed("openai"),
        inference: None,
        model_context_tokens: 128_000,
        api_key: Cow::Borrowed(""),
        inference_host: Cow::Borrowed("api.openai.com"),
        base_url: None,
        repository_binding: None,
        context: ContextBudget {
            tool_window: 8,
            memory_checkpoint_every: 4,
            stage_chunk_threshold: 0.7,
            model: Cow::Borrowed("gpt-4o-mini"),
            context_cap_tokens: 128_000,
        },
    };
    let unprivileged = SubagentSpec {
        type_name: "research".to_owned(),
        system_prompt: "inspect code".to_owned(),
        allowed_tools: vec!["file_read".to_owned()],
        write_tools: false,
        mcp_tools: false,
        subagent_tools: false,
        parent_checkpoint_id: None,
        share_branch: None,
        root_durable_task_id: None,
    };

    narrow_policy(&mut policy, &unprivileged);

    assert_eq!(
        policy.mcp_servers,
        [] as [af_wire::policy::McpServerPolicy<'_>; 0]
    );
    assert!(!policy.tools.iter().any(|t| t.as_ref() == "tool_search"));
    assert!(!policy.tools.iter().any(|t| t.starts_with("mcp__")));
}

#[test]
fn refusal_variants_lineage_row_fallbacks_and_head_refresh_delay_cap() {
    // Every SubagentRefusal variant maps code, detail, and Display cleanly.
    for reason in [
        SubagentRefusal::DepthCapReached,
        SubagentRefusal::OpenCapReached,
        SubagentRefusal::RoleExists,
        SubagentRefusal::PrivilegeDenied,
        SubagentRefusal::ModelDenied,
        SubagentRefusal::UnknownRole,
        SubagentRefusal::LaneNotFound,
        SubagentRefusal::LaneCancelled,
    ] {
        assert!(reason.code().as_str().starts_with("UZ-"));
        assert_ne!(reason.to_string(), "");
    }

    let spec = SubagentSpec {
        type_name: BUILTIN_VERIFIER.to_owned(),
        system_prompt: "verify".to_owned(),
        allowed_tools: vec!["read_file".to_owned(), "send_message".to_owned()],
        write_tools: false,
        mcp_tools: false,
        subagent_tools: false,
        parent_checkpoint_id: Some(id(9)),
        share_branch: None,
        root_durable_task_id: Some(id(10)),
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
        subagent_spec: None,
        created_at: now,
        updated_at: now,
    }
    .into_row();
    assert_eq!(row.parent_lane_id, id(5));
    assert_eq!(row.role, "research");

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
    assert_eq!(ctx.role.as_ref(), BUILTIN_VERIFIER);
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
