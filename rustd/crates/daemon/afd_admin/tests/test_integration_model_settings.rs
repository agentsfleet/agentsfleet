//! Model settings and pricing remain one atomic revision under concurrent edits.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "integration fixtures fail loudly"
)]

use af_core::catalogue::{Metadata, Price};
use af_core::{error_code, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::inference::{InferenceApi, InputKind, ModelInference, default_inputs};
use afd_admin::{CreateModel, DeleteModel, Model, ModelInput, ModelUpdate, Models};
use afd_db::{
    Db,
    config::DbRole,
    test_util::{TestDatabase, mint_id},
};
use jiff::Timestamp;

/// The instant every model here is minted at.
const NOW: Timestamp = Timestamp::constant(1_725_000_000, 0);

fn settings(api: InferenceApi, limit: u32) -> ModelInference {
    ModelInference {
        api,
        base_url: "https://models.example.com/v1".into(),
        dialect: None,
        max_output_tokens: limit,
        max_input_tokens: None,
        inputs: default_inputs(),
    }
}
/// A replacement holding `context`, one open-ended tier at `rate`, and
/// `inference` (absent keeps what is saved).
fn rates(context: i32, rate: i64, inference: Option<&ModelInference>) -> ModelUpdate {
    ModelUpdate {
        metadata: Metadata {
            display_name: "Settings fixture".into(),
            context_cap_tokens: context,
            context_source_url: "https://example.test/models/settings".into(),
            context_verified_at: NOW,
            advanced: false,
        },
        prices: vec![Price {
            effective_from: NOW,
            effective_until: None,
            prompt_tokens_above: 0,
            input_nanos_per_mtok: rate,
            cached_input_nanos_per_mtok: 0,
            cache_write_nanos_per_mtok: None,
            cache_write_5m_nanos_per_mtok: None,
            cache_write_1h_nanos_per_mtok: None,
            output_nanos_per_mtok: rate,
            source_url: "https://example.test/pricing".into(),
            verified_at: NOW,
            conditions: "Synthetic settings fixture; no provider request.".into(),
        }],
        inference: inference.cloned(),
        decision: None,
    }
}
async fn read(models: &Models, id: &Uuid7) -> Model {
    models
        .list()
        .await
        .expect("read settings")
        .into_iter()
        .find(|model| model.id == *id)
        .expect("owned model exists")
}
async fn stamp(db: &Db, id: &Uuid7) -> (i64, String) {
    sqlx::query_as(
        "SELECT context_cap_tokens::bigint, updated_at::text FROM model.platform_models WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&mut *db.acquire().await.expect("owned connection"))
    .await
    .expect("saved row")
}

#[tokio::test]
async fn saved_inference_round_trips_preserves_on_rates_only_updates_and_refuses_invalid_replacements()
 {
    let lane = TestDatabase::shared();
    let db = lane.open(DbRole::Api, &[]).await;
    let models = Models::new(db.clone(), Entropy::new());
    let model = create(&models, InferenceApi::Responses, 32768).await;
    assert_eq!(
        model.details.inference.as_ref(),
        Some(&settings(InferenceApi::Responses, 32768))
    );
    assert_eq!(read(&models, &model.id).await, model);
    assert!(
        models
            .update(&model.id, rates(128_000, 2, None), NOW)
            .await
            .expect("rates only")
    );
    assert_eq!(
        read(&models, &model.id).await.details.inference.as_ref(),
        model.details.inference.as_ref()
    );
    assert_invalid_updates(&models, &db, &model.id).await;
    replace_inference(&models, &model.id).await;
    assert_eq!(
        models.delete(&model.id).await.expect("owned cleanup"),
        DeleteModel::Deleted
    );
    assert!(
        !models
            .update(&model.id, rates(128_000, 3, None), NOW)
            .await
            .expect("missing row")
    );
    drop(models);
    drop(db);
    lane.cleanup().await;
}

async fn create(models: &Models, api: InferenceApi, output: u32) -> Model {
    let input = ModelInput {
        provider: format!("settings-{}", mint_id()),
        model_name: "owner/model-next".into(),
        details: rates(128_000, 1, Some(&settings(api, output))),
    };
    let CreateModel::Created(model) = models
        .create(input, NOW)
        .await
        .expect("configured model creates")
    else {
        panic!("new identity")
    };
    *model
}

async fn assert_invalid_updates(models: &Models, db: &Db, id: &Uuid7) {
    let before = read(models, id).await;
    let stamp_before = stamp(db, id).await;
    for invalid in [
        settings(InferenceApi::Chat, 128_001),
        ModelInference {
            base_url: "http://models.example".into(),
            ..settings(InferenceApi::Chat, 1)
        },
        ModelInference {
            inputs: vec![InputKind::Image],
            ..settings(InferenceApi::Chat, 1)
        },
    ] {
        let error = models
            .update(id, rates(128_000, 999, Some(&invalid)), NOW)
            .await
            .expect_err("invalid settings refuse");
        assert_eq!(error.code(), error_code::INVALID_REQUEST);
        assert_eq!(
            read(models, id).await,
            before,
            "refusal cannot partially change prices or configuration"
        );
        assert_eq!(stamp(db, id).await, stamp_before);
    }
}

async fn replace_inference(models: &Models, id: &Uuid7) {
    let replacement = ModelInference {
        inputs: vec![InputKind::Text, InputKind::Image, InputKind::Pdf],
        ..settings(InferenceApi::Messages, 65536)
    };
    assert!(
        models
            .update(id, rates(128_000, 3, Some(&replacement)), NOW)
            .await
            .expect("API and limit change")
    );
    assert_eq!(
        read(models, id).await.details.inference.as_ref(),
        Some(&replacement)
    );
    assert!(
        models.update(id, rates(1, 3, None), NOW).await.is_err(),
        "a context-only edit must validate saved output limits"
    );
}

#[tokio::test]
async fn concurrent_rate_and_inference_updates_keep_a_valid_saved_pair() {
    let lane = TestDatabase::shared();
    let db = lane.open(DbRole::Api, &[]).await;
    let models = Models::new(db.clone(), Entropy::new());
    let model = create(&models, InferenceApi::Chat, 65536).await;
    let replacement = settings(InferenceApi::Responses, 32768);
    let (rate_update, setting_update) = tokio::join!(
        models.update(&model.id, rates(64_000, 2, None), NOW),
        models.update(&model.id, rates(128_000, 3, Some(&replacement)), NOW),
    );
    assert!(setting_update.expect("explicit configuration update"));
    let final_model = read(&models, &model.id).await;
    assert_eq!(final_model.details.inference.as_ref(), Some(&replacement));
    let expected_rate = if rate_update.is_ok() { 2 } else { 3 };
    assert_eq!(
        final_model
            .details
            .prices
            .first()
            .map(|price| price.input_nanos_per_mtok),
        Some(expected_rate)
    );
    assert!(
        final_model.details.metadata.context_cap_tokens
            >= i32::try_from(replacement.max_output_tokens).expect("fixture limit")
    );
    assert_eq!(
        models.delete(&model.id).await.expect("owned cleanup"),
        DeleteModel::Deleted
    );
    drop(models);
    drop(db);
    lane.cleanup().await;
}

#[tokio::test]
async fn catalogue_list_preserves_order_and_mutations_emit_tracing_events() {
    let capture = af_core::test_util::trace::Capture::install();
    let lane = TestDatabase::shared();
    let db = lane.open(DbRole::Api, &[]).await;
    let models = Models::new(db.clone(), Entropy::new());
    let owned = create(&models, InferenceApi::Chat, 4096).await;
    let all = models.list().await.expect("canonical catalogue reads");
    assert!(all.iter().any(|row| row.id == owned.id));
    assert!(all.windows(2).all(|pair| {
        let [before, after] = pair else {
            return false;
        };
        (&before.provider, &before.model_name) <= (&after.provider, &after.model_name)
    }));
    models.delete(&owned.id).await.expect("owned cleanup");
    let actions: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("model_catalogue_mutated"))
        .filter_map(|event| event.field("action").map(str::to_owned))
        .collect();
    assert!(
        actions.iter().any(|a| a == "created") && actions.iter().any(|a| a == "deleted"),
        "expected created and deleted model_catalogue_mutated events, got {actions:?}"
    );
    drop(models);
    drop(db);
    lane.cleanup().await;
}
