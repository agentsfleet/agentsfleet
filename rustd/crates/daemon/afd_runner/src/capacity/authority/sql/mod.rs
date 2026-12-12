pub(super) const CONTEXT: &str = "prove runner connection ownership";
pub(super) const ACQUIRE: &str = include_str!("acquire.sql");
pub(super) const CHECK: &str = include_str!("check.sql");
pub(crate) const EXTEND_HEARTBEAT: &str = include_str!("extend_heartbeat.sql");
pub(super) const PREPARE: &str = include_str!("prepare.sql");
pub(crate) const SELECT_CANCELLED_ATTEMPTS: &str = include_str!("select_cancelled_attempts.sql");
