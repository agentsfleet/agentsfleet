//! Every `af_context` test file, in one test binary.
//!
//! All suites here are pure in-memory unit proofs (using thread-local trace
//! capture where needed), so aggregating them eliminates six extra link steps.

mod support;

#[path = "lifecycle.rs"]
mod lifecycle;
#[path = "recovery.rs"]
mod recovery;
#[path = "refusals.rs"]
mod refusals;
#[path = "retained.rs"]
mod retained;
#[path = "tracing.rs"]
mod tracing;
#[path = "validation.rs"]
mod validation;
#[path = "window.rs"]
mod window;
#[path = "work.rs"]
mod work;
