-- Immutable spawn-time subagent specification on child `exec.lanes` rows.
-- Holds only fields absent from `exec.lanes` columns (`type_name`,
-- `system_prompt`, intersected `allowed_tools`, capability flags,
-- `parent_checkpoint_id`, `share_branch`, and optional `root_durable_task_id`).
-- Readers: `afd_fleet::run::issue` (child `ExecutionPolicy` narrowing and
-- workspace handoff), `afd_fleet::subagent::spawn` (depth-2 privilege
-- intersection), and `afd_fleet::subagent::rollup` (durable-task budget rollup).
ALTER TABLE exec.lanes
    ADD COLUMN subagent_spec JSONB;
