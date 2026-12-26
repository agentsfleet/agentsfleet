//! Every `afd_approval` test file, in one test binary.
//!
//! cargo runs test BINARIES serially and the tests inside one in parallel, so
//! each extra binary was a serial stretch re-paying process start and its own
//! datastore connections. The support module is declared once and reached as
//! `crate::lane`.
//!
//! # Aggregation is not what made this suite safe
//!
//! The audit that preceded it grepped the suite files for `total()`, `COUNT(`
//! and unfiltered listings, found none, and cleared the crate. It was looking
//! in the wrong place: the count lives in `lane::event_count`, a support
//! helper, and the tests that call it read as `lane.event_count().await`. The
//! suite went red on it three runs running.
//!
//! What makes it safe is `docs/architecture/testing.md` rules ISO-1 to ISO-3, and those
//! hold at any binary count: every test mints its own workspace and fleet.
//! Both tests in one file already ran concurrently, so neither this file nor
//! its absence ever changed that.

#[path = "support/tail_watch.rs"]
#[allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
mod tail_watch;

#[path = "support/gate_lane.rs"]
#[allow(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
mod lane;

#[path = "support/access_lane.rs"]
mod access_lane;

#[path = "test_integration_access_restore.rs"]
mod test_integration_access_restore;
#[path = "test_integration_access_restrictions.rs"]
mod test_integration_access_restrictions;
#[path = "test_integration_fleet_repositories.rs"]
mod test_integration_fleet_repositories;
#[path = "test_integration_gate_kinds.rs"]
mod test_integration_gate_kinds;
#[path = "test_integration_inbox.rs"]
mod test_integration_inbox;
#[path = "test_integration_inbox_continuation.rs"]
mod test_integration_inbox_continuation;
#[path = "test_integration_inbox_decider_name.rs"]
mod test_integration_inbox_decider_name;
#[path = "test_integration_inbox_late.rs"]
mod test_integration_inbox_late;
#[path = "test_integration_inbox_paging.rs"]
mod test_integration_inbox_paging;
#[path = "test_integration_inbox_resolved_once.rs"]
mod test_integration_inbox_resolved_once;
#[path = "test_integration_inbox_resolved_once_race.rs"]
mod test_integration_inbox_resolved_once_race;
#[path = "test_integration_inbox_tail.rs"]
mod test_integration_inbox_tail;
#[path = "test_integration_inbox_tail_continuation.rs"]
mod test_integration_inbox_tail_continuation;
#[path = "test_integration_resolve_behind_stop.rs"]
mod test_integration_resolve_behind_stop;

#[path = "error_surface.rs"]
mod error_surface;

#[path = "test_integration_inbox_connection.rs"]
mod test_integration_inbox_connection;
