//! Every `afd_api_wire` test file, in one test binary.
//!
//! One binary for the reason `af_wire`'s `wire_suite.rs` gives: cargo runs
//! test binaries serially, and these suites share no datastore.

// Gated with the feature it grades: the schema is the other half of the test.
#[path = "redaction.rs"]
mod redaction;
// Gated with the feature it grades: without `openapi` there are no schemas.
#[cfg(feature = "openapi")]
#[path = "schema.rs"]
mod schema;
