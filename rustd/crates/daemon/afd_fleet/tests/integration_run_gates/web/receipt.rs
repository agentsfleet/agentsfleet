//! A replacement run repeating a dead run's search reads the stored answer.

use af_core::id::Uuid7;
use af_wire::web::{SearchRequest, WEB_DEADLINE};
use serde_json::Value;
use tokio::time::Instant;

use super::{BOTH, Scenario, success};
use crate::support::Fixtures;

// Value: protects=a replacement run asking the search its dead predecessor was
// answered reads the stored answer and the vendor sees one request; fails_when=
// the receipt is keyed by run, so the replacement's search dispatches again;
// why_new=reservations counted per run, which no replacement shares; seam=the
// web verb over live Postgres, the second run issued by the real assignment.
#[tokio::test]
#[ignore = "needs live datastores: make test-integration-rustd"]
async fn a_replacement_run_reuses_the_web_receipt_and_charges_no_vendor() {
    let f = Fixtures::create().await;
    // One scripted reply: a second physical dispatch fails the vendor.
    let s = Scenario::new(&f, BOTH, vec![success()]).await;
    let first = s.search().await.expect("the dead run's search answers");

    let dead = s.live.run_id();
    f.lapse_holder(&dead, &s.live.ready.fleet).await;
    let assigned = super::super::assign(&f, &s.live.ready).await;
    let payload = super::super::drive(&f, &s.live.ready, assigned)
        .await
        .expect("the lapsed turn is issued again");
    let run = payload
        .get("run_id")
        .and_then(Value::as_str)
        .expect("replacement run id");
    let run = Uuid7::parse(run).expect("an issued run id");
    assert_ne!(run, dead, "the turn has a replacement run");
    let fence = payload
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("replacement fence");
    let request = garde::Unvalidated::new(SearchRequest {
        fencing_token: fence,
        call_number: 1,
        query: "release notes".to_owned(),
    })
    .validate()
    .expect("valid web search");

    let again = s
        .plane
        .web_search(
            &s.live.ready.runner,
            run.clone(),
            &request,
            Instant::now() + WEB_DEADLINE,
        )
        .await
        .expect("the replacement reads the receipt");

    assert_eq!(again, first, "the replacement read the dead run's answer");
    assert_eq!(s.vendor.seen().len(), 1, "the vendor saw one request");
    let charged: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(call_count),0)::bigint FROM thread.run_web_calls WHERE run_id=$1",
    )
    .bind(&run)
    .fetch_one(&mut *f.database.acquire().await.expect("ledger connection"))
    .await
    .expect("replacement reservations");
    assert_eq!(charged, 0, "the replacement reserved no dispatch");
}
