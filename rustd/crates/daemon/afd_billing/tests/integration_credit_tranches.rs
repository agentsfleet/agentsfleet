//! Credit-tranche billing, low-balance per-attempt holds, and 2-second async
//! settlement proofs against live PostgreSQL.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "live-schema integration preconditions fail loudly"
)]

#[path = "credit_tranches/fixture.rs"]
mod fixture;
#[path = "credit_tranches/hold.rs"]
mod hold;
#[path = "credit_tranches/settler.rs"]
mod settler;
#[path = "credit_tranches/tranche.rs"]
mod tranche;
