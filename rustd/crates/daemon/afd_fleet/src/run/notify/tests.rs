use super::{Failure, NotifyRuntime};

#[tokio::test]
async fn default_notify_runtime_initializes_pushover_vendor() {
    let _capture = af_core::test_util::trace::Capture::install();
    let runtime = NotifyRuntime::default();
    let err = runtime
        .vendor_with(|| Err("synthetic client init failure"))
        .await
        .err();
    assert!(err.is_some());
    assert!(runtime.vendor().await.ok().is_some());
}

#[test]
fn notify_error_detail_matches_failure_sentence() {
    for failure in [
        Failure::NotConnected,
        Failure::Unconfigured,
        Failure::AllowanceExhausted,
        Failure::VendorRefused {
            status: 400,
            detail: "bad".to_owned(),
        },
        Failure::DeadlineExceeded,
    ] {
        let expected = failure.sentence();
        let error = crate::Error::from(failure);
        assert_eq!(error.detail(), expected);
    }
}
