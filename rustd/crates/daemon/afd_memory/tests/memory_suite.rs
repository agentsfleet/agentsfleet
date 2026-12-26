//! Every memory integration suite, in one test binary.
//!
//! The Postgres-backed tests sit in `integration_*` modules, so the unit lane
//! compiles them without a datastore and `make test-integration` runs them
//! against the real schema. A test needing no datastore sits outside those
//! modules and runs in the unit lane.

#[path = "support/provider.rs"]
mod provider;
#[path = "support/workspace.rs"]
mod workspace;

#[path = "integration_claim_hold.rs"]
mod integration_claim_hold;
#[path = "integration_forget.rs"]
mod integration_forget;
#[path = "integration_refusal.rs"]
mod integration_refusal;
#[path = "integration_shared.rs"]
mod integration_shared;
#[path = "integration_store.rs"]
mod integration_store;

#[path = "integration_capture_concurrency.rs"]
mod integration_capture_concurrency;
#[path = "integration_forgotten_turns.rs"]
mod integration_forgotten_turns;
#[path = "integration_hybrid.rs"]
mod integration_hybrid;
#[path = "integration_hybrid_edges.rs"]
mod integration_hybrid_edges;
#[path = "integration_hybrid_search_guards.rs"]
mod integration_hybrid_search_guards;
#[path = "integration_ingest_wake.rs"]
mod integration_ingest_wake;
#[path = "integration_late_turns.rs"]
mod integration_late_turns;
#[path = "integration_memory_metrics.rs"]
mod integration_memory_metrics;
#[path = "integration_offered_facts.rs"]
mod integration_offered_facts;
#[path = "integration_quota_cooldown.rs"]
mod integration_quota_cooldown;
