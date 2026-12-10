//! Every database proof owns its people, workspace, models and fleets.
//!
//! Named `integration_*` so the unit lane compiles them without datastores;
//! `make test-integration` runs them.

#![expect(
    clippy::expect_used,
    reason = "fixture preconditions fail the proof loudly"
)]

mod create;
mod create_image;
mod delete;
mod fixture;
mod output;
mod patch;
mod seed;

use af_core::id::Uuid7;

fn mint() -> Uuid7 {
    afd_db::test_util::mint_id()
}
