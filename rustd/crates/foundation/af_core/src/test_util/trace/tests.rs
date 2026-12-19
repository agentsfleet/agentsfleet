use std::time::Duration;

use super::{Capture, SERIAL, serial_within};

/// A capture after a test that panicked holding one still starts: that
/// panic proved nothing about this test.
#[test]
fn a_capture_starts_after_a_test_panicked_holding_one() {
    let panicked = std::thread::spawn(|| {
        let _capture = Capture::install();
        std::panic::resume_unwind(Box::new("a test failed holding its capture"));
    })
    .join();

    let capture = Capture::install();

    assert!(panicked.is_err(), "the holder unwound");
    assert!(
        capture.events().is_empty(),
        "the next capture started clean"
    );
}

/// A capture still blocked when its patience runs out fails, naming the
/// wait, rather than hanging every capturing test behind it.
#[test]
#[should_panic(expected = "for another test's log capture to end")]
fn a_capture_that_cannot_start_fails_naming_the_wait() {
    let _held = SERIAL.lock();

    drop(serial_within(Duration::ZERO));
}
