//! Static SQL statements for cross-turn async subagents on `loops.threads`.

pub(super) const LOAD_LANE_LINEAGE: &str = include_str!("load_lane_lineage.sql");
pub(super) const INSERT_ROLE: &str = include_str!("insert_role.sql");
pub(super) const FIND_ROLE: &str = include_str!("find_role.sql");
pub(super) const LOCK_LANES: &str = include_str!("lock_lanes.sql");
pub(super) const LOCK_DURABLE_TASK: &str = include_str!("lock_durable_task.sql");
pub(super) const LOCK_ROOT_LANE: &str = include_str!("lock_root_lane.sql");
pub(super) const LOCK_TREE_DESCENDANTS: &str = include_str!("lock_tree_descendants.sql");
pub(super) const MARK_LANE_FAILED: &str = include_str!("mark_lane_failed.sql");
pub(super) const COUNT_OPEN_SUBAGENTS: &str = include_str!("count_open_subagents.sql");
pub(super) const CHECK_MODEL_ALLOWED: &str = include_str!("check_model_allowed.sql");
pub(super) const INSERT_CHILD_LANE: &str = include_str!("insert_child_lane.sql");
pub(super) const RESOLVE_RECIPIENT: &str = include_str!("resolve_recipient.sql");
pub(super) const DELIVER_MESSAGE: &str = include_str!("deliver_message.sql");
pub(super) const LIST_TREE_SUBAGENTS: &str = include_str!("list_tree_subagents.sql");
pub(super) const LIST_FLEET_SUBAGENTS: &str = include_str!("list_fleet_subagents.sql");
pub(super) const KILL_SUBTREE: &str = include_str!("kill_subtree.sql");
pub(crate) const KILL_ALL_DESCENDANTS: &str = include_str!("kill_all_descendants.sql");
pub(super) const KILL_ROOT_AND_DESCENDANTS: &str = include_str!("kill_root_and_descendants.sql");
pub(super) const ROLLUP_DURABLE_TASK_USAGE: &str = include_str!("rollup_durable_task_usage.sql");
pub(super) const LOAD_SHARE_OVERLAYS: &str = include_str!("load_share_overlays.sql");
pub(super) const GC_SUBAGENT_CHECKPOINTS: &str = include_str!("gc_subagent_checkpoints.sql");
