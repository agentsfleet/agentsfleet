//! Strictly monotonic connect timestamps for sealed connector grants.

use std::sync::atomic::{AtomicI64, Ordering};

use jiff::Timestamp;

/// The last connect stamp this process handed out, in epoch milliseconds: the
/// unit the handle stores it in, and the step a strictly later one moves by.
///
/// The broker's credential cache is keyed on a fingerprint over the handle's
/// non-rotating fields, and several of those are constants or account-scoped.
/// Without a strictly increasing stamp, reconnecting to a different account
/// inside one millisecond would produce the same fingerprint and serve the
/// previous account's cached token until it expired.
static LAST_CONNECT_STAMP: AtomicI64 = AtomicI64::new(0);

/// A connect stamp strictly later than every one this process has handed out.
pub(super) fn connected_at(now: Timestamp) -> Timestamp {
    let mut previous = LAST_CONNECT_STAMP.load(Ordering::Relaxed);
    loop {
        let next = now.as_millisecond().max(previous.saturating_add(1));
        match LAST_CONNECT_STAMP.compare_exchange_weak(
            previous,
            next,
            Ordering::AcqRel,
            Ordering::Relaxed,
        ) {
            Ok(_won) => return Timestamp::from_millisecond(next).unwrap_or(now),
            Err(current) => previous = current,
        }
    }
}
