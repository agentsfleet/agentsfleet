//! The caller cannot substitute their own account's credentials or prices.

use super::super::seed::{INPUT_NANOS_PER_MTOK, OUTPUT_NANOS_PER_MTOK};
use super::{Fixture, list};
use serde_json::json;

#[tokio::test]
#[ignore = "needs live Postgres: make test-integration-rustd"]
async fn model_choices_use_workspace_owner_and_exact_priced_eligibility() {
    let f = Fixture::create().await;
    let other = Fixture::create().await;
    sqlx::query("UPDATE model.tenant_models SET selected=true WHERE id=$1")
        .bind(&f.model)
        .execute(&mut *f.db.acquire().await.expect("fixture connection"))
        .await
        .expect("select the owner's default");
    let page = list(&f, "?purpose=runtime").await;
    let items = page["items"].as_array().expect("bounded model page");
    let own = items
        .iter()
        .find(|item| item["ref"] == json!(f.model))
        .expect("owner's configured selection");
    assert_eq!(own["eligibility"], json!({"runtime":true}));
    assert_eq!(own["is_default"], true);
    assert!(
        items
            .iter()
            .all(|item| item["is_default"] == (item["ref"] == json!(f.model)))
    );
    assert_eq!(
        own["pricing"]["input_nanos_per_million"],
        INPUT_NANOS_PER_MTOK.to_string()
    );
    assert_eq!(
        own["pricing"]["output_nanos_per_million"],
        OUTPUT_NANOS_PER_MTOK.to_string()
    );
    assert_eq!(
        own["pricing"]["runtime_nanos_per_second"],
        afd_billing::RUN_NANOS_PER_SEC.to_string()
    );
    assert_eq!(own["max_output_tokens"], 8192);
    assert!(!items.iter().any(|item| item["ref"] == json!(other.model)));
    assert!(!page.to_string().contains("secret_ref"));
    assert!(!page.to_string().contains("fixture-model-key"));
    assert!(page["total"].is_null());
    other.cleanup().await;
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live Postgres: make test-integration-rustd"]
async fn missing_credential_metadata_removes_the_choice_without_fallback() {
    let f = Fixture::create().await;
    sqlx::query("UPDATE vault.secrets SET meta_has_key=false WHERE workspace_id=$1")
        .bind(&f.workspace)
        .execute(&mut *f.db.acquire().await.expect("fixture connection"))
        .await
        .expect("remove usable metadata");
    let page = list(&f, "?purpose=runtime").await;
    assert!(
        !page["items"]
            .as_array()
            .expect("page")
            .iter()
            .any(|item| item["ref"] == json!(f.model))
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live Postgres: make test-integration-rustd"]
async fn a_model_that_routes_nowhere_is_listed_but_never_for_a_runtime_choice() {
    let mut f = Fixture::create().await;
    let unroutable = f.unroutable_model().await;
    let reference = json!(unroutable);

    let all = list(&f, "").await;
    let runtime = list(&f, "?purpose=runtime").await;

    let listed = all["items"]
        .as_array()
        .expect("a bounded page")
        .iter()
        .find(|item| item["ref"] == reference)
        .expect("every registered model is listed");
    assert_eq!(listed["eligibility"], json!({"runtime": false}));
    assert!(
        !runtime["items"]
            .as_array()
            .expect("a bounded page")
            .iter()
            .any(|item| item["ref"] == reference),
        "a runtime choice is never offered a model that routes nowhere"
    );
    f.cleanup().await;
}
