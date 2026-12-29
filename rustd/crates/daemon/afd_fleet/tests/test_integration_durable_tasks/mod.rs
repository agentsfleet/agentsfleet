//! Complete native task transitions under the fleet's ordinary run and queue.
#![cfg(feature = "test-util")]
#![expect(clippy::expect_used, reason = "scenario prerequisites fail loudly")]

mod accept_cost;
mod approval_and_settle_races;
mod bindings;
mod capacity;
mod controls;
pub(crate) mod decisions;
mod exhaustion;
mod fixture;
mod flat_continuation;
mod fold_barrier;
mod gained_durable_task;
mod input_answers;
mod input_receipts;
mod inputs_page;
mod per_task_rows;
mod qualification;
mod race_edges;
mod read_deadline;
mod receipt_branches;
mod replay_reads;
mod report_evidence;
mod report_notice;
mod report_settlement;
mod report_usage;
mod settlement_edges;
mod shared_reads;
mod slack_access;
mod stored_state;
mod task_edits;
mod task_inputs;
mod task_runs;
mod task_tools;
mod tenant_placement;
mod transition_events;
