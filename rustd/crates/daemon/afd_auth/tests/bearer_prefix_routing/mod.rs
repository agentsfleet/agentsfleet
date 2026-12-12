//! Which credential class a presented value routes to, and
//! what each class does with it.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

mod classification;
mod credential;
mod resolution;
mod session_token;

use af_core::id::Uuid7;
use afd_auth::api_key::VerifiedApiKey;
use afd_auth::credential::Presented;
use afd_auth::directory::{Liveness, RunnerRecord};
use afd_auth::principal::Subject;

const TENANT: &str = "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
const RUNNER: &str = "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a6c";
const WORKSPACE: &str = "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a7d";
const SUBJECT: &str = "user_2aXyTest";
/// A body of the shape the runner minter produces: 32 random bytes as lower-case hex.
const BODY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn uuid(text: &str) -> Uuid7 {
    Uuid7::parse(text).expect("a valid v7 identifier")
}

fn subject() -> Subject {
    Subject::new(SUBJECT).expect("a non-blank subject")
}

fn present(raw: &str) -> Presented {
    Presented::new(raw).expect("a non-blank credential")
}

fn verified_key() -> VerifiedApiKey {
    VerifiedApiKey {
        id: "ak_test_key_id".into(),
        subject: subject(),
        name: "ci-key".into(),
    }
}

fn live_machine(degraded: bool) -> RunnerRecord {
    RunnerRecord {
        runner: uuid(RUNNER),
        degraded,
        live: Liveness::Live,
    }
}

/// Runs a future to completion on a current-thread runtime.
fn block_on<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a current-thread runtime")
        .block_on(future)
}
