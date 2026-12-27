//! Signing and capability fixtures shared by the identity suite.
#![allow(
    dead_code,
    reason = "the identity suite shares fixtures across distinct signing and capability scenarios"
)]

pub(crate) mod capability;
pub(crate) mod signing;

#[expect(
    clippy::expect_used,
    reason = "a test cannot proceed without its own runtime"
)]
pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a current-thread runtime")
        .block_on(future)
}

/// One millisecond, the step that puts a clock just past a window's edge.
pub(crate) const ONE_MS: std::time::Duration = std::time::Duration::from_millis(1);

/// Where every capability suite's clock starts.
///
/// Arbitrary, and identical across every window test on purpose: the
/// assertions are about elapsed time from a common origin, so one name is what
/// keeps them comparable.
pub(crate) const CLOCK_ORIGIN: jiff::Timestamp = jiff::Timestamp::constant(1_000, 0);
