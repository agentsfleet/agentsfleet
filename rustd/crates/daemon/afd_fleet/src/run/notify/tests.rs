use super::NotifyRuntime;

#[tokio::test]
async fn default_notify_runtime_initializes_pushover_vendor() {
    let runtime = NotifyRuntime::default();
    assert!(runtime.vendor().await.ok().is_some());
}
