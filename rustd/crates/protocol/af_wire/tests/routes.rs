//! Every runner route, as the router, the published document and the runner
//! read it.
//!
//! The templates are composed from segments, so a typo in one segment moves
//! every route under it at once and nothing else in the build notices: the
//! router, the published document's attributes and the runner's client all
//! follow the same constant. This snapshot is where such a move shows up, as a
//! diff a reviewer reads.

use af_wire::paths;

/// Each template reads as the route a runner joins, one per line.
#[test]
fn test_route_templates_compose_from_their_segments() {
    let routes = [
        ("enrol", paths::ADMIN_RUNNERS),
        ("self", paths::RUNNER_SELF),
        ("stream", paths::RUNNER_STREAM),
        ("credentials_mint", paths::RUNNER_CREDENTIALS_MINT),
        ("memory", paths::RUN_MEMORY),
        ("memory_recall", paths::RUN_MEMORY_RECALL),
        ("tool_calls", paths::RUN_ITEMS),
        ("schedules", paths::RUN_SCHEDULES),
        ("schedule", paths::RUN_SCHEDULE),
        ("schedule_runs", paths::RUN_SCHEDULE_RUNS),
        ("triggers", paths::RUN_TRIGGERS),
        ("trigger", paths::RUN_TRIGGER),
        ("access", paths::RUN_ACCESS),
        ("output", paths::RUN_OUTPUT),
        ("searches", paths::RUN_SEARCHES),
        ("extracts", paths::RUN_EXTRACTS),
        ("messages", paths::RUN_MESSAGES),
        ("durable_task_inputs", paths::RUN_DURABLE_TASK_INPUTS),
        ("durable_task_effects", paths::RUN_DURABLE_TASK_EFFECTS),
        ("durable_task_effect", paths::RUN_DURABLE_TASK_EFFECT),
        ("durable_task_decisions", paths::RUN_DURABLE_TASK_DECISIONS),
        ("durable_task_decision", paths::RUN_DURABLE_TASK_DECISION),
    ];
    let rendered = routes
        .iter()
        .map(|(name, template)| format!("{name:<22} {template}"))
        .collect::<Vec<_>>()
        .join("\n");
    insta::assert_snapshot!(rendered, @r"
    enrol                  /v1/admin/runners
    self                   /v1/runners/me
    stream                 /v1/runners/me/stream
    credentials_mint       /v1/runners/me/credentials/mint
    memory                 /v1/runners/me/runs/{run_id}/memory
    memory_recall          /v1/runners/me/runs/{run_id}/memory/recall
    tool_calls             /v1/runners/me/runs/{run_id}/items
    schedules              /v1/runners/me/runs/{run_id}/schedules
    schedule               /v1/runners/me/runs/{run_id}/schedules/{schedule_id}
    schedule_runs          /v1/runners/me/runs/{run_id}/schedules/{schedule_id}/runs
    triggers               /v1/runners/me/runs/{run_id}/triggers
    trigger                /v1/runners/me/runs/{run_id}/triggers/{trigger_id}
    access                 /v1/runners/me/runs/{run_id}/access
    output                 /v1/runners/me/runs/{run_id}/output
    searches               /v1/runners/me/runs/{run_id}/searches
    extracts               /v1/runners/me/runs/{run_id}/extracts
    messages               /v1/runners/me/runs/{run_id}/messages
    durable_task_inputs    /v1/runners/me/runs/{run_id}/durable_tasks/inputs
    durable_task_effects   /v1/runners/me/runs/{run_id}/durable_tasks/effects
    durable_task_effect    /v1/runners/me/runs/{run_id}/durable_tasks/effects/{effect_id}
    durable_task_decisions /v1/runners/me/runs/{run_id}/durable_tasks/decisions
    durable_task_decision  /v1/runners/me/runs/{run_id}/durable_tasks/decisions/{call_id}
    ");
}

/// The runner presents the same segments the router matches: a held run's
/// tool-call records, joined the way the client joins it, match the template with the id
/// in place of its parameter.
#[test]
fn test_a_joined_run_route_matches_its_template() {
    let run = "019a0000-0000-7000-8000-000000000001";
    let joined = format!("{}/{run}/{}", paths::RUNNER_RUNS, paths::RUN_ITEMS_SUFFIX);
    assert_eq!(joined, paths::RUN_ITEMS.replace("{run_id}", run));
}

/// The three fleet-to-fleet routes sit under one held run, so a runner
/// reaches them only through a run it proves.
#[test]
fn runner_routes_snapshot_lists_the_three_fleet_routes() {
    let routes = [
        ("steers", paths::RUN_STEERS),
        ("fleets", paths::RUN_FLEETS),
        ("fleet_turns", paths::RUN_FLEET_TURNS),
    ];
    let rendered = routes
        .iter()
        .map(|(name, template)| format!("{name:<12} {template}"))
        .collect::<Vec<_>>()
        .join("\n");
    insta::assert_snapshot!(rendered, @r"
    steers       /v1/runners/me/runs/{run_id}/steers
    fleets       /v1/runners/me/runs/{run_id}/fleets
    fleet_turns  /v1/runners/me/runs/{run_id}/fleets/{fleet_id}/turns
    ");
}
