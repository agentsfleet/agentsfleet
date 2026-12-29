//! Every memory integration suite, in one test binary.
//!
//! The Postgres-backed tests sit in `test_integration_*` modules, so the unit lane
//! compiles them without a datastore and `make test-integration` runs them
//! against the real schema. A test needing no datastore sits outside those
//! modules and runs in the unit lane.

#[path = "support/provider.rs"]
mod provider;
#[path = "support/workspace.rs"]
mod workspace;

#[path = "test_integration_claim_hold.rs"]
mod test_integration_claim_hold;
#[path = "test_integration_forget.rs"]
mod test_integration_forget;
#[path = "test_integration_refusal.rs"]
mod test_integration_refusal;
#[path = "test_integration_shared.rs"]
mod test_integration_shared;
#[path = "test_integration_store.rs"]
mod test_integration_store;

#[path = "test_integration_capture_concurrency.rs"]
mod test_integration_capture_concurrency;
#[path = "test_integration_fk_race.rs"]
mod test_integration_fk_race;
#[path = "test_integration_forgotten_turns.rs"]
mod test_integration_forgotten_turns;
#[path = "test_integration_hybrid.rs"]
mod test_integration_hybrid;
#[path = "test_integration_hybrid_edges.rs"]
mod test_integration_hybrid_edges;
#[path = "test_integration_hybrid_search_guards.rs"]
mod test_integration_hybrid_search_guards;
#[path = "test_integration_ingest_wake.rs"]
mod test_integration_ingest_wake;
#[path = "test_integration_late_turns.rs"]
mod test_integration_late_turns;
#[path = "test_integration_memory_metrics.rs"]
mod test_integration_memory_metrics;
#[path = "test_integration_offered_facts.rs"]
mod test_integration_offered_facts;
#[path = "test_integration_quota_cooldown.rs"]
mod test_integration_quota_cooldown;
#[path = "test_integration_recall_short_circuit.rs"]
mod test_integration_recall_short_circuit;
#[path = "test_integration_round_trip_cost.rs"]
mod test_integration_round_trip_cost;
