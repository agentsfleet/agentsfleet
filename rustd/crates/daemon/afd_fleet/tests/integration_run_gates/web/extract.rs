use af_core::error_code;
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::time::Duration;

use super::{BOTH, Fixtures, Reply, Scenario};

const URL: &str = "https://1.1.1.1/guide";

#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_web_call_that_may_not_leave_reaches_no_vendor() {
    let f = Fixtures::create().await;
    let mut s = Scenario::new(&f, BOTH, vec![]).await;
    f.set_network(&s.live.ready.fleet, "restricted", false)
        .await;
    assert_eq!(
        s.search().await.expect_err("private search").code(),
        error_code::WEB_NETWORK_RESTRICTED
    );
    assert_eq!(
        s.extract(URL).await.expect_err("private extract").code(),
        error_code::WEB_NETWORK_RESTRICTED
    );
    f.set_network(&s.live.ready.fleet, "public", false).await;
    for url in [
        "https://169.254.169.254/",
        "https://localhost/",
        "http://example.org",
        "https://someone@example.org/private",
        "https://@1.1.1.1/private",
    ] {
        assert_eq!(
            s.extract(url).await.expect_err("invalid target").code(),
            error_code::WEB_INVALID_URL
        );
    }
    let mut db = f.database.acquire().await.expect("fleet status fixture");
    sqlx::query("UPDATE fleet.fleets SET status='archived' WHERE id=$1")
        .bind(&s.live.ready.fleet)
        .execute(&mut *db)
        .await
        .expect("archive the fleet");
    let cancelled = s
        .search()
        .await
        .expect_err("an archived fleet cannot dispatch");
    assert_eq!(cancelled.code(), error_code::RUN_CANCELLED);
    drop(db);
    s.fence += 1;
    assert_eq!(
        s.extract(URL).await.expect_err("stale fence").code(),
        error_code::RUN_STALE_FENCING_TOKEN
    );
    assert_eq!(s.reservations(&f).await, 0);
    assert!(s.vendor.seen().is_empty());
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn an_extract_returns_the_pages_markdown() {
    let f = Fixtures::create().await;
    let page = Reply::new(
        StatusCode::OK,
        json!({"results":[{"url":URL,"full_content":"## The page"}],"errors":[]}),
    );
    let error = |status| {
        Reply::new(
            StatusCode::OK,
            json!({"results":[],"errors":[{"url":URL,"error_type":"http_error","http_status_code":status}]}),
        )
    };
    let invalid = Reply::new(
        StatusCode::OK,
        json!({"results":[{"url":URL,"excerpts":["wrong field"]}],"errors":[]}),
    );
    let s = Scenario::new(&f, BOTH, vec![page, error(404), invalid, error(429)]).await;
    let result = s.extract(URL).await.expect("extract returns full page");
    assert_eq!(result.content, "## The page");
    assert_eq!(result.url, URL);
    assert_eq!(s.reservations(&f).await, 1);
    assert_eq!(
        s.vendor
            .seen()
            .first()
            .expect("one extract request")
            .body
            .pointer("/advanced_settings/full_content")
            .and_then(Value::as_bool),
        Some(true)
    );
    for code in [
        error_code::WEB_PAGE_UNAVAILABLE,
        error_code::WEB_EXTRACT_INVALID_RESPONSE,
    ] {
        let error = s
            .extract(URL)
            .await
            .expect_err("invalid or definitive result");
        assert_eq!(error.code(), code);
        assert!(
            !error
                .web_failure()
                .expect("typed failure")
                .local_read_permitted()
        );
    }
    let retry = s
        .extract(URL)
        .await
        .expect_err("temporary per-page failure");
    assert!(
        retry
            .web_failure()
            .expect("web failure")
            .local_read_permitted()
    );
    f.cleanup().await;
}

// Value: protects=a page the vendor answered is still answered when its receipt
// cannot be kept, and the lost receipt is said once with the run and the
// vendor; fails_when=a failed receipt write fails the call the vendor already
// charged for, or passes without a record; why_new=the unkept-receipt arm had
// no case; seam=the web verb over a database of its own whose run-web ledger
// rejects every answer written to it.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn an_extract_whose_receipt_cannot_be_kept_still_answers_the_page_and_says_so() {
    let f = Fixtures::create_isolated().await;
    let page = Reply::new(
        StatusCode::OK,
        json!({"results":[{"url":URL,"full_content":"## The page"}],"errors":[]}),
    );
    let s = Scenario::new(&f, BOTH, vec![page]).await;
    let owner = f
        .shared_lane()
        .open(afd_db::config::DbRole::Migrator, &[])
        .await;
    let mut connection = owner.acquire().await.expect("the lane owner's connection");
    for statement in [
        "CREATE FUNCTION thread.refuse_receipt() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'receipt refused' USING ERRCODE = 'P0001'; END $$",
        "CREATE TRIGGER refuse_receipt BEFORE UPDATE OF response ON thread.run_web_calls \
         FOR EACH ROW EXECUTE FUNCTION thread.refuse_receipt()",
    ] {
        sqlx::query(statement)
            .execute(&mut *connection)
            .await
            .expect("the injected refusal installs");
    }
    drop(connection);
    let capture = af_core::test_util::trace::Capture::install();

    let answered = s
        .extract(URL)
        .await
        .expect("the vendor's page is answered without its receipt");

    assert_eq!(answered.content, "## The page");
    let unkept: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("web_receipt_unwritten"))
        .collect();
    assert_eq!(unkept.len(), 1);
    let run = s.live.run_id();
    assert_eq!(
        unkept.first().and_then(|event| event.field("run_id")),
        Some(run.as_str())
    );
    assert!(
        unkept
            .first()
            .and_then(|event| event.field("error_code"))
            .is_some()
    );
    let kept: bool = sqlx::query_scalar(
        "SELECT bool_or(response IS NOT NULL) FROM thread.run_web_calls WHERE run_id = $1",
    )
    .bind(&run)
    .fetch_one(&mut *f.database.acquire().await.expect("ledger connection"))
    .await
    .expect("the run's ledger");
    assert!(!kept, "no receipt was stored");
    drop(capture);
    owner.close().await;
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn extraction_rechecks_fallback_and_counts_only_physical_attempts() {
    let f = Fixtures::create().await;
    let denied = Reply::new(StatusCode::FORBIDDEN, Value::Null);
    let unreachable = Reply::new(
        StatusCode::OK,
        json!({"results":[],"errors":[{"url":URL,"error_type":"connect_error","http_status_code":null}]}),
    );
    let cooling = Reply::new(StatusCode::TOO_MANY_REQUESTS, Value::Null).cooling(30);
    let s = Scenario::new(&f, BOTH, vec![denied, unreachable, cooling]).await;
    let refused = s.extract(URL).await.expect_err("invalid vendor access");
    assert_eq!(refused.code(), error_code::WEB_VENDOR_UNCONFIGURED);
    assert!(
        !refused
            .web_failure()
            .expect("vendor refusal")
            .local_read_permitted()
    );
    for (wait, paid) in [
        (None, 2),
        (Some(Duration::from_secs(30)), 3),
        (Some(Duration::from_secs(30)), 3),
    ] {
        let outage = s
            .extract(URL)
            .await
            .expect_err("vendor temporarily unavailable");
        assert_eq!(outage.code(), error_code::WEB_EXTRACT_UNAVAILABLE);
        let detail = outage
            .web_failure()
            .expect("outage can permit one direct read");
        assert!(detail.local_read_permitted());
        assert_eq!(detail.retry_after(), wait);
        assert_eq!(s.reservations(&f).await, paid);
    }
    f.set_network(&s.live.ready.fleet, "restricted", false)
        .await;
    let restricted = s
        .extract(URL)
        .await
        .expect_err("restricted while vendor is cooling");
    assert_eq!(restricted.code(), error_code::WEB_NETWORK_RESTRICTED);
    assert!(
        !restricted
            .web_failure()
            .expect("policy refusal")
            .local_read_permitted()
    );
    assert_eq!(s.vendor.seen().len(), 3);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_fleet_restricted_during_extraction_cannot_fall_back() {
    let f = Fixtures::create().await;
    let mut restrict = Reply::new(StatusCode::SERVICE_UNAVAILABLE, Value::Null);
    restrict.restrict = true;
    let s = Scenario::new(&f, BOTH, vec![restrict]).await;
    let refusal = s
        .extract(URL)
        .await
        .expect_err("policy must be checked after vendor outage");
    assert_eq!(refusal.code(), error_code::WEB_NETWORK_RESTRICTED);
    assert!(
        !refusal
            .web_failure()
            .expect("policy refusal")
            .local_read_permitted()
    );
    assert_eq!(s.reservations(&f).await, 1);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_failed_reservation_sends_nothing_and_confers_no_fallback() {
    let f = Fixtures::create_isolated().await;
    let s = Scenario::new(&f, BOTH, vec![]).await;
    let admin = f
        .shared_lane()
        .open(afd_db::config::DbRole::Migrator, &[])
        .await;
    let mut connection = admin.acquire().await.expect("isolated table owner");
    sqlx::query("REVOKE INSERT ON thread.run_web_calls FROM api_runtime")
        .execute(&mut *connection)
        .await
        .expect("inject a reservation failure");
    drop(connection);
    let error = s.extract(URL).await.expect_err("no ledger reservation");
    assert_eq!(error.code(), error_code::WEB_RESERVATION_UNAVAILABLE);
    assert!(
        !error
            .web_failure()
            .expect("reservation failure")
            .local_read_permitted()
    );
    assert_eq!(
        s.search().await.expect_err("search cannot reserve").code(),
        error_code::WEB_RESERVATION_UNAVAILABLE
    );
    assert!(s.vendor.seen().is_empty());
    assert_eq!(s.reservations(&f).await, 0);
    admin.close().await;
    f.cleanup().await;
}
