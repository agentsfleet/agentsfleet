//! A request's fallback choice can change while the first vendor is working.

use std::sync::Arc;

use af_core::error_code;
use af_wire::web::WEB_DEADLINE;
use afd_vault::{Deleted, SecretName};
use axum::http::StatusCode;
use serde_json::Value;
use tokio::sync::Barrier;

use super::{BOTH, Fixtures, Reply, Scenario, failed};

#[tokio::test]
async fn a_fallback_that_lost_its_key_or_started_cooling_is_skipped() {
    let f = Fixtures::create().await;
    for revoke_key in [true, false] {
        let pause = Arc::new(Barrier::new(2));
        let mut first = failed();
        first.pause = Some(Arc::clone(&pause));
        let mut replies = vec![first];
        if !revoke_key {
            replies.extend([
                failed(),
                Reply::new(StatusCode::TOO_MANY_REQUESTS, Value::Null).cooling(60),
            ]);
        }
        let s = Scenario::new(&f, BOTH, replies).await;
        let change = async {
            pause.wait().await;
            if revoke_key {
                let removed = s
                    .plane
                    .vault
                    .directory()
                    .delete(
                        &s.admin,
                        &SecretName::parse("search-exa").expect("vendor bag name"),
                    )
                    .await
                    .expect("remove the platform key before fallback");
                assert_eq!(removed, Deleted::Removed);
            } else {
                let second = s
                    .search()
                    .await
                    .expect_err("the second search received the rate limit");
                assert_eq!(second.code(), error_code::WEB_VENDORS_FAILED);
            }
            pause.wait().await;
        };
        let (result, ()) =
            tokio::time::timeout(WEB_DEADLINE, async { tokio::join!(s.search(), change) })
                .await
                .expect("the vendor answered within the web deadline");
        let error = result.expect_err("the first request's fallback is no longer eligible");
        assert_eq!(error.code(), error_code::WEB_VENDORS_FAILED);
        let detail = error.web_failure().expect("typed web outcome").detail();
        assert!(detail.contains("parallel (HTTP 500)"));
        assert!(!detail.contains("exa"));
        let seen = s.vendor.seen();
        let vendors: Vec<_> = seen.iter().map(|call| call.name.as_str()).collect();
        if revoke_key {
            assert_eq!(vendors, ["parallel"]);
            assert_eq!(s.reservations(&f).await, 1);
        } else {
            assert_eq!(vendors, ["parallel", "parallel", "exa"]);
            assert_eq!(s.reservations(&f).await, 3);
        }
    }
    f.cleanup().await;
}
