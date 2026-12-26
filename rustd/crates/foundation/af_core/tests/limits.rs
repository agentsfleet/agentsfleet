//! Worker-count bounds: the wire path clamps, the operator path refuses.
#![expect(
    clippy::unwrap_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::limits::{self, WorkerCount};

/// The most workers the stored column holds.
const COLUMN_MAX: u32 = 2_147_483_647;

/// Catches the regression that would matter: refusing an out-of-range
/// assignment instead of clamping it, which would leave a runner unenrolled
/// where today it enrolls with a corrected count.
#[test]
fn should_clamp_rather_than_refuse_on_the_assignment_path() {
    assert_eq!(WorkerCount::clamping(0).get(), limits::MIN_WORKERS);
    assert_eq!(WorkerCount::clamping(1).get(), 1);
    assert_eq!(WorkerCount::clamping(COLUMN_MAX).get(), COLUMN_MAX);
    assert_eq!(WorkerCount::clamping(COLUMN_MAX + 1).get(), COLUMN_MAX);
    assert_eq!(WorkerCount::clamping(u32::MAX).get(), COLUMN_MAX);
}

/// A host takes as many workers as it is given: no count of our own refuses
/// or lowers one.
#[test]
fn should_take_more_than_sixty_four_workers() {
    assert_eq!(WorkerCount::clamping(65).get(), 65);
    assert_eq!(WorkerCount::new(1_000).unwrap().get(), 1_000);
}

/// The clamp is idempotent: re-assigning a stored value cannot walk it further.
#[test]
fn should_clamp_idempotently() {
    for raw in [0, 1, 32, COLUMN_MAX, COLUMN_MAX + 1, u32::MAX] {
        let once = WorkerCount::clamping(raw);
        let twice = WorkerCount::clamping(once.get());
        assert_eq!(once, twice, "clamping {raw} twice moved it");
    }
}

/// The clamp result is always inside the declared range — the invariant the
/// type exists to carry, checked over the boundary classes rather than restated.
#[test]
fn should_always_produce_a_value_inside_the_declared_range() {
    for raw in [0, 1, 2, 1_000, COLUMN_MAX, COLUMN_MAX + 1, u32::MAX] {
        let workers = WorkerCount::clamping(raw).get();
        assert!(
            (limits::MIN_WORKERS..=limits::MAX_WORKERS).contains(&workers),
            "clamping {raw} produced {workers}, outside the range"
        );
    }
}

#[test]
fn should_reject_out_of_range_on_the_operator_path() {
    for raw in [0, COLUMN_MAX + 1, u32::MAX] {
        let err = WorkerCount::new(raw).unwrap_err();
        assert!(err.is_out_of_range(), "{raw}: {err}");
        assert_eq!(err.code().as_str(), "UZ-REQ-001");
        let rendered = err.to_string();
        assert!(rendered.contains("worker_count"), "{rendered}");
        assert!(rendered.contains(&raw.to_string()), "{rendered}");
    }
    for raw in [1, 32, COLUMN_MAX] {
        assert_eq!(WorkerCount::new(raw).unwrap().get(), raw);
    }
}

#[test]
fn should_default_to_a_single_worker() {
    assert_eq!(WorkerCount::default().get(), limits::DEFAULT_WORKERS);
    assert_eq!(WorkerCount::default().get(), 1);
}

/// Wire decoding follows the assignment path, not the operator path: a stored
/// out-of-range value must not fail a runner's heartbeat decode.
#[test]
fn should_clamp_when_decoded_from_the_wire() {
    assert_eq!(serde_json::from_str::<WorkerCount>("0").unwrap().get(), 1);
    assert_eq!(
        serde_json::from_str::<WorkerCount>("4294967295")
            .unwrap()
            .get(),
        COLUMN_MAX
    );
    assert_eq!(serde_json::from_str::<WorkerCount>("8").unwrap().get(), 8);
    assert_eq!(
        serde_json::to_string(&WorkerCount::clamping(8)).unwrap(),
        "8"
    );
}

/// The error's rendered form is what an operator reads, and its `source` is what
/// a caller unwraps. Both are public contract; neither is exercised by the
/// accessor tests above.
///
/// A range violation is a ROOT error: nothing caused it, the value was simply
/// out of range. So `source()` is `None`, and that is the assertion. It used to
/// return the private `ErrorKind`, which was wrong twice over — it published a
/// `pub(crate)` type's message through a public trait, and it made every chain
/// walker print this error's own text a second time as its first "cause".
#[test]
fn should_render_the_error_with_its_code_and_have_no_cause() {
    use std::error::Error as _;

    let err = WorkerCount::new(0).unwrap_err();
    let rendered = err.to_string();
    assert!(rendered.starts_with("[UZ-REQ-001]"), "{rendered}");
    assert!(rendered.contains("1..=2147483647"), "{rendered}");
    assert!(
        err.source().is_none(),
        "a root error has no cause; returning our own kind would repeat {rendered}"
    );
    // Not an identifier failure, so the other accessor must stay false — the
    // accessors have to discriminate, not merely return true for everything.
    assert!(!err.is_id_shape());
    assert!(err.is_out_of_range());
    // Debug is derived but is public surface; assert it names the type.
    assert!(format!("{err:?}").contains("OutOfRange"), "{err:?}");
}
