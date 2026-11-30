//! Original-expiry checks use database time after the shared host lock.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions must fail loudly"
)]

mod cancellation;
mod connection;
mod context_load;
mod context_save;
mod expiry;
mod fixture;
mod holders;
mod lock_wait;
mod replica;
mod replicas;
