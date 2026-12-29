//! A live run is assigned what its fleet receives while it works, and its report
//! settles what it read, against live Postgres.
//!
//! The assignment is one statement and the settle three more, so these drive the
//! run store rather than the whole plane: what they prove is which rows the
//! statements touch, in which order, under which fence.
//!
//! Named `test_integration_*` so the unit lane compiles and lints these without
//! datastores; `make test-integration` is the only lane that runs them.
#![cfg(feature = "test-util")]

mod assignments;
mod conversations;
mod fast_path;
mod limits;
mod settles;
mod stop;
mod support;
mod terminal;
mod waiting;
