-- Pre-launch query performance indexes and schedule iteration constraint.
--
-- Readers:
-- - `afd_approval::sql::sweep_expired_gates` and `next_expiring_gate` read
--   `idx_approvals_pending_expires_at_id` without scanning across fleets.
-- - `afd_cron::timer::sql::list_fleet_timers` and `afd_cron::sql::list_for_fleet`
--   read `idx_timers_fleet_active_fire` and `idx_timers_schedule_active_fire`.
-- - `afd_turns::view::history::select_tool_call` reads
--   `idx_items_fleet_fence_sequence_unlinked` for purged-run tool call lookups.
-- - `afd_fleet_ops::sql::select_runner_run_page` reads
--   `idx_runs_runner_id_workspace_id_created_at_id` for workspace-filtered pages.

CREATE INDEX idx_approvals_pending_expires_at_id
    ON fleet.approvals (expires_at, id)
    WHERE resolved_at IS NULL;

CREATE INDEX idx_timers_fleet_active_fire
    ON loops.timers (fleet_id, fire_at, id)
    WHERE cancelled_at IS NULL AND fired_at IS NULL AND fleet_id IS NOT NULL;

CREATE INDEX idx_timers_schedule_active_fire
    ON loops.timers (schedule_id, fire_at)
    WHERE cancelled_at IS NULL AND fired_at IS NULL AND schedule_id IS NOT NULL;

ALTER TABLE fleet.schedules
    ADD CONSTRAINT ck_schedules_max_iterations_positive
    CHECK (max_iterations IS NULL OR max_iterations > 0);

CREATE INDEX idx_items_fleet_fence_sequence_unlinked
    ON loops.items (fleet_id, fencing_token, sequence)
    WHERE run_id IS NULL;

CREATE INDEX idx_runs_runner_id_workspace_id_created_at_id
    ON loops.runs (runner_id, workspace_id, created_at DESC, id DESC);
