//! Real native schedule mutations and reloadable private history share one commit.
#![expect(clippy::expect_used, reason = "test preconditions fail loudly")]

#[path = "activity/fixture.rs"]
mod fixture;
#[path = "activity/lifecycle.rs"]
mod lifecycle;
#[path = "activity/queued.rs"]
mod queued;
#[path = "support/cron_lane.rs"]
mod support;
