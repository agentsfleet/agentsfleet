use af_core::error_code;
use af_wire::inference::{InferenceApi, ModelInference};
use af_wire::reasoning::Effort;
use afd_admin::{CreateModel, ModelInput, ModelUpdate, PlatformKeyInput, SetPlatformKey};

use super::{Lane, NOW, catalogue_version, details};

#[tokio::test]
async fn changing_the_route_cannot_strand_the_active_platform_effort() {
    let lane = Lane::create().await;
    let inference = ModelInference {
        api: InferenceApi::Chat,
        base_url: "https://blaze.e2enetworks.net/v1".into(),
        dialect: None,
        max_output_tokens: 8192,
        max_input_tokens: None,
        inputs: af_wire::inference::default_inputs(),
    };
    let input = ModelInput {
        provider: "blazeinfer".into(),
        model_name: "deepseek-ai/deepseek-v4.1-flash-1214".into(),
        details: ModelUpdate {
            inference: Some(inference.clone()),
            ..details(false)
        },
    };
    let key = |reasoning_effort| PlatformKeyInput {
        provider: input.provider.clone(),
        model: input.model_name.clone(),
        reasoning_effort,
        ..lane.key_input()
    };
    let CreateModel::Created(model) = lane
        .models
        .create(input.clone(), NOW)
        .await
        .expect("creates")
    else {
        unreachable!("the reviewed model is new in the isolated database");
    };
    assert!(matches!(
        lane.keys
            .set(key(Some(Effort::Max)))
            .await
            .expect("saves max"),
        SetPlatformKey::Set(_)
    ));

    let updated = ModelUpdate {
        inference: Some(ModelInference {
            max_output_tokens: 4096,
            ..inference
        }),
        ..details(false)
    };
    assert!(
        lane.models
            .update(&model.id, updated.clone(), NOW)
            .await
            .expect("updates a supported route")
    );

    let mut changed = updated.clone();
    changed
        .inference
        .as_mut()
        .expect("the model has inference")
        .base_url = "https://models.example.test/v1".into();
    let before = catalogue_version(&lane).await;
    assert_eq!(
        lane.keys
            .set(key(Some(Effort::Off)))
            .await
            .expect("a typed effort refusal"),
        SetPlatformKey::UnsupportedEffort
    );
    let refusal = lane
        .models
        .update(&model.id, changed.clone(), NOW)
        .await
        .expect_err("the active effort guards its route");
    assert_eq!(refusal.code(), error_code::INVALID_REQUEST);
    assert!(
        refusal
            .detail()
            .starts_with("Clear the active platform reasoning effort")
    );
    assert_eq!(catalogue_version(&lane).await, before);
    let saved = lane.models.list().await.expect("reads the catalogue");
    assert_eq!(saved.first().expect("the platform model").details, updated);
    let keys = lane.keys.list().await.expect("reads the platform key");
    assert_eq!(
        keys.first().expect("the active default").reasoning_effort,
        Some(Effort::Max)
    );

    assert!(matches!(
        lane.keys.set(key(None)).await.expect("clears max"),
        SetPlatformKey::Set(_)
    ));
    assert!(
        lane.models
            .update(&model.id, changed, NOW)
            .await
            .expect("updates after clearing")
    );
    lane.cleanup().await;
}
