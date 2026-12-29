//! Every fleet-plane integration suite, in one test binary.
//!
//! One binary rather than eighteen: cargo runs test BINARIES serially and
//! the tests inside one binary in parallel, so eighteen binaries were
//! eighteen serial stretches that each re-paid process start, dynamic
//! linking, and its own datastore connections. The support modules are
//! declared once here and reached as `crate::<name>` from each suite,
//! which is the shape `afd_api` already uses for its four planes.

mod test_integration_durable_tasks;
mod test_integration_installed;
mod test_integration_issue_lifecycle;
mod test_integration_model_seed;
mod test_integration_run_renewal;
mod test_integration_subagents;
mod test_integration_turn_checkpoints;

#[path = "support/fleet_grants.rs"]
mod grants;

#[path = "support/fleet_queue.rs"]
mod queue;
#[path = "support/fleet_recovery_seed.rs"]
mod recovery_seed;
#[path = "support/fleet_report_commit.rs"]
mod report_commit;
#[path = "support/fleet_report_reads.rs"]
mod report_reads;
#[path = "support/fleet_report_seed/mod.rs"]
mod report_seed;
#[path = "support/fleet_requests.rs"]
mod requests;
#[path = "support/fleet_rows.rs"]
mod rows;
#[path = "support/fleet_run_reads.rs"]
mod run_reads;
#[path = "support/fleet_run_seed.rs"]
mod seed;
#[path = "support/fleet_fixtures.rs"]
mod support;
#[path = "support/fleet_tenant_runners.rs"]
mod tenant_runners;
#[path = "support/view_heartbeat.rs"]
mod view_heartbeat;

#[path = "test_integration_access_policy.rs"]
mod test_integration_access_policy;
#[path = "test_integration_activity_publish.rs"]
mod test_integration_activity_publish;
#[path = "test_integration_assignment_delivery.rs"]
mod test_integration_assignment_delivery;
mod test_integration_credential_mint;
#[path = "test_integration_effect_items.rs"]
mod test_integration_effect_items;
#[path = "test_integration_effect_replacement.rs"]
mod test_integration_effect_replacement;
#[path = "test_integration_issue_host.rs"]
mod test_integration_issue_host;
#[path = "test_integration_item_retention.rs"]
mod test_integration_item_retention;
mod test_integration_ledger_queue;
#[path = "test_integration_memory_capture.rs"]
mod test_integration_memory_capture;
#[path = "test_integration_memory_capture_cost.rs"]
mod test_integration_memory_capture_cost;
#[path = "test_integration_memory_load_order.rs"]
mod test_integration_memory_load_order;
#[path = "test_integration_money_gates.rs"]
mod test_integration_money_gates;
#[path = "test_integration_money_gates_debt.rs"]
mod test_integration_money_gates_debt;
mod test_integration_parked_sandbox;
#[path = "test_integration_reply_destination.rs"]
mod test_integration_reply_destination;
#[path = "test_integration_report_commit.rs"]
mod test_integration_report_commit;
#[path = "test_integration_report_fence.rs"]
mod test_integration_report_fence;
#[path = "test_integration_report_ingest_scrub.rs"]
mod test_integration_report_ingest_scrub;
#[path = "test_integration_report_items.rs"]
mod test_integration_report_items;
#[path = "test_integration_report_memory.rs"]
mod test_integration_report_memory;
mod test_integration_report_owes_destination;
#[path = "test_integration_report_pricing.rs"]
mod test_integration_report_pricing;
#[path = "test_integration_report_question.rs"]
mod test_integration_report_question;
#[path = "test_integration_report_refused_release.rs"]
mod test_integration_report_refused_release;
#[path = "test_integration_report_statement.rs"]
mod test_integration_report_statement;
#[path = "test_integration_report_uncached.rs"]
mod test_integration_report_uncached;
#[path = "test_integration_run_affinity.rs"]
mod test_integration_run_affinity;
#[path = "test_integration_run_assign.rs"]
mod test_integration_run_assign;
#[path = "test_integration_run_assignment_race.rs"]
mod test_integration_run_assignment_race;
#[path = "test_integration_run_billing_races.rs"]
mod test_integration_run_billing_races;
#[path = "test_integration_run_block.rs"]
mod test_integration_run_block;
#[path = "test_integration_run_caches.rs"]
mod test_integration_run_caches;
#[path = "test_integration_run_edges.rs"]
mod test_integration_run_edges;
#[path = "test_integration_run_expiry_lock.rs"]
mod test_integration_run_expiry_lock;
#[path = "test_integration_run_fairness.rs"]
mod test_integration_run_fairness;
mod test_integration_run_folds;
mod test_integration_run_gates;
#[path = "test_integration_run_history.rs"]
mod test_integration_run_history;
#[path = "test_integration_run_issue.rs"]
mod test_integration_run_issue;
#[path = "test_integration_run_issue_lock_wait.rs"]
mod test_integration_run_issue_lock_wait;
#[path = "test_integration_run_issue_refusals.rs"]
mod test_integration_run_issue_refusals;
#[path = "test_integration_run_issue_stop.rs"]
mod test_integration_run_issue_stop;
mod test_integration_run_issue_uploads;
#[path = "test_integration_run_plan.rs"]
mod test_integration_run_plan;
#[path = "test_integration_run_release.rs"]
mod test_integration_run_release;
#[path = "test_integration_run_started.rs"]
mod test_integration_run_started;
#[path = "test_integration_run_triggers.rs"]
mod test_integration_run_triggers;
#[path = "test_integration_run_verbs.rs"]
mod test_integration_run_verbs;
#[path = "test_integration_run_verbs_retired.rs"]
mod test_integration_run_verbs_retired;
#[path = "test_integration_runner_admin.rs"]
mod test_integration_runner_admin;
mod test_integration_runner_beat;
#[path = "test_integration_runner_maintenance.rs"]
mod test_integration_runner_maintenance;
#[path = "test_integration_runner_retire.rs"]
mod test_integration_runner_retire;
#[path = "test_integration_runner_row.rs"]
mod test_integration_runner_row;
#[path = "test_integration_runner_tenant.rs"]
mod test_integration_runner_tenant;
#[path = "test_integration_runner_views.rs"]
mod test_integration_runner_views;
#[path = "test_integration_runner_views_malformed.rs"]
mod test_integration_runner_views_malformed;
#[path = "test_integration_rw_checkpoint_locks.rs"]
mod test_integration_rw_checkpoint_locks;
#[path = "test_integration_standing_projection_cost.rs"]
mod test_integration_standing_projection_cost;
mod test_integration_statements;
#[path = "test_integration_steer_admitted_stamp.rs"]
mod test_integration_steer_admitted_stamp;
#[path = "test_integration_tenant_placement/mod.rs"]
mod test_integration_tenant_placement;
mod test_integration_terminal_redelivery;
#[path = "test_integration_unanswered_notice.rs"]
mod test_integration_unanswered_notice;
#[path = "test_integration_usage_report.rs"]
mod test_integration_usage_report;
#[path = "test_integration_usage_report_cost.rs"]
mod test_integration_usage_report_cost;
#[path = "test_integration_wall_counters.rs"]
mod test_integration_wall_counters;
#[path = "verdict_matrix.rs"]
mod verdict_matrix;

#[path = "test_integration_run_issue_capacity.rs"]
mod test_integration_run_issue_capacity;

#[path = "test_integration_checkpoint_maintenance_wake.rs"]
mod test_integration_checkpoint_maintenance_wake;
#[path = "test_integration_memory_capture_race.rs"]
mod test_integration_memory_capture_race;
#[path = "test_integration_next_reap_expiry.rs"]
mod test_integration_next_reap_expiry;
#[path = "test_integration_uploads/mod.rs"]
mod test_integration_uploads;
