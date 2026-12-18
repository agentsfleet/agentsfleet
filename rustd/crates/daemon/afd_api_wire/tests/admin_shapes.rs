//! Frozen field-level shapes for the admin catalogues.
#![expect(clippy::expect_used, reason = "tests inspect JSON fixtures")]

use std::borrow::Cow;

use afd_api_wire::admin::{
    AdminModelCreate, AdminModelCreated, AdminModelItem, AdminModelPatch, AdminModelUpdated,
    AdminModelsResponse, PlatformKeyDeactivateResponse, PlatformKeyItem, PlatformKeySetResponse,
    PlatformKeysResponse,
};
use afd_api_wire::catalogue::{CatalogueMetadata, CataloguePrice};
use garde::Validate as _;

/// The instant every fixture's evidence was verified at.
const VERIFIED: jiff::Timestamp = jiff::Timestamp::constant(1_760_000_000, 0);

/// One model with its evidence and a single open-ended base tier.
fn item() -> AdminModelItem<'static> {
    AdminModelItem {
        inference: None,
        decision: None,
        id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d01"),
        provider: Cow::Borrowed("anthropic"),
        model_id: Cow::Borrowed("claude-opus-5"),
        metadata: CatalogueMetadata {
            display_name: Cow::Borrowed("Opus 5"),
            context_cap_tokens: 200_000,
            context_source_url: Cow::Borrowed("https://example.test/models"),
            context_verified_at: VERIFIED,
            advanced: false,
        },
        prices: vec![CataloguePrice {
            effective_from: VERIFIED,
            effective_until: None,
            prompt_tokens_above: 0,
            input_nanos_per_mtok: 5,
            cached_input_nanos_per_mtok: 1,
            cache_write_nanos_per_mtok: None,
            cache_write_5m_nanos_per_mtok: Some(6),
            cache_write_1h_nanos_per_mtok: None,
            output_nanos_per_mtok: 25,
            source_url: Cow::Borrowed("https://example.test/pricing"),
            verified_at: VERIFIED,
            conditions: Cow::Borrowed(""),
        }],
    }
}

/// [`item`] as the wire spells it, before any envelope field.
fn item_json() -> serde_json::Value {
    serde_json::json!({"id":"0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d01","provider":"anthropic","model_id":"claude-opus-5",
        "metadata":{"display_name":"Opus 5","context_cap_tokens":200_000,"context_source_url":"https://example.test/models",
            "context_verified_at":"2025-10-09T08:53:20Z","advanced":false},
        "prices":[{"effective_from":"2025-10-09T08:53:20Z","effective_until":null,"prompt_tokens_above":0,
            "input_nanos_per_mtok":"5","cached_input_nanos_per_mtok":"1","cache_write_nanos_per_mtok":null,
            "cache_write_5m_nanos_per_mtok":"6","cache_write_1h_nanos_per_mtok":null,"output_nanos_per_mtok":"25",
            "source_url":"https://example.test/pricing","verified_at":"2025-10-09T08:53:20Z","conditions":""}]})
}

#[test]
fn admin_catalogue_wire_shapes_are_metadata_only() {
    let models = AdminModelsResponse {
        next_cursor: None,
        models: vec![item()],
        request_id: Cow::Borrowed("req-models"),
    };
    assert_eq!(
        serde_json::to_value(models).expect("model response serializes"),
        serde_json::json!({"models":[item_json()],"next_cursor":null,"request_id":"req-models"})
    );
}

#[test]
fn model_patch_leaves_saved_protocol_requirements_to_native_validation() {
    let metadata = item_json().get("metadata").expect("model metadata").clone();
    let patch = serde_json::json!({"metadata":metadata,"prices":[]}).to_string();
    let patch: AdminModelPatch<'_> = serde_json::from_str(&patch).expect("metadata-only patch");
    assert!(
        patch.validate().is_ok(),
        "a saved decision-only model has no coding rates"
    );
    assert!(patch.inference.is_none());
    assert!(
        patch.decision.is_none(),
        "omitted settings remain unchanged"
    );

    let create = serde_json::json!({
        "provider":"typesafe", "model_id":"decision-fixture", "metadata":metadata, "prices":[]
    })
    .to_string();
    let create: AdminModelCreate<'_> = serde_json::from_str(&create).expect("new model shape");
    let refused = create
        .validate()
        .expect_err("a new model needs a protocol schedule");
    assert!(refused.to_string().contains("prices"));
}

#[test]
fn test_platform_key_success_shapes_never_reveal_key_material() {
    let keys = PlatformKeysResponse {
        keys: vec![PlatformKeyItem {
            provider: Cow::Borrowed("anthropic"),
            source_workspace_id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02"),
            model: Some(Cow::Borrowed("claude-opus-5")),
            active: true,
            updated_at: jiff::Timestamp::constant(1_725_000_000, 0),
        }],
        request_id: Cow::Borrowed("req-keys"),
    };
    let set = PlatformKeySetResponse {
        provider: Cow::Borrowed("anthropic"),
        model: Cow::Borrowed("claude-opus-5"),
        source_workspace_id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02"),
        active: true,
        request_id: Cow::Borrowed("req-set"),
    };
    let deactivated = PlatformKeyDeactivateResponse {
        provider: Cow::Borrowed("anthropic"),
        active: false,
        request_id: Cow::Borrowed("req-delete"),
    };

    let json = serde_json::to_value(keys).expect("key response serializes");
    assert_eq!(json.get("request_id"), Some(&serde_json::json!("req-keys")));
    let key = json
        .get("keys")
        .and_then(serde_json::Value::as_array)
        .and_then(|keys| keys.first())
        .expect("response holds its one key");
    assert_eq!(key.get("model"), Some(&serde_json::json!("claude-opus-5")));
    assert!(key.get("api_key").is_none());
    assert!(key.get("ciphertext").is_none());
    assert_eq!(
        serde_json::to_value(set).expect("set response serializes"),
        serde_json::json!({"provider":"anthropic","model":"claude-opus-5","source_workspace_id":"0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02","active":true,"request_id":"req-set"})
    );
    assert_eq!(
        serde_json::to_value(deactivated).expect("delete response serializes"),
        serde_json::json!({"provider":"anthropic","active":false,"request_id":"req-delete"})
    );
}

#[test]
fn test_model_mutation_success_shapes() {
    let model = item();
    let created = AdminModelCreated {
        model,
        request_id: Cow::Borrowed("req-create"),
    };
    let updated = AdminModelUpdated {
        id: Cow::Borrowed("0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d01"),
        updated: true,
        request_id: Cow::Borrowed("req-update"),
    };

    assert_eq!(
        serde_json::to_value(created).expect("create response serializes"),
        {
            let mut expected = item_json();
            expected
                .as_object_mut()
                .expect("an item is an object")
                .insert("request_id".into(), serde_json::json!("req-create"));
            expected
        }
    );
    assert_eq!(
        serde_json::to_value(updated).expect("update response serializes"),
        serde_json::json!({"id":"0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d01","updated":true,"request_id":"req-update"})
    );
}

#[test]
fn admin_create_shape_carries_and_validates_inference_inputs() {
    let mut create_body = item_json();
    create_body.as_object_mut().expect("object").remove("id");
    create_body.as_object_mut().expect("object").insert(
        "inference".into(),
        serde_json::json!({
            "api": "gemini",
            "base_url": "https://generativelanguage.googleapis.com",
            "max_output_tokens": 65536,
            "inputs": ["text", "image", "pdf", "audio", "video"]
        }),
    );
    let create_text = create_body.to_string();
    let created: AdminModelCreate<'_> =
        serde_json::from_str(&create_text).expect("create body parses");
    created.validate().expect("create validates");
    assert_eq!(
        created.inference.as_ref().expect("inference").inputs,
        vec![
            af_wire::inference::InputKind::Text,
            af_wire::inference::InputKind::Image,
            af_wire::inference::InputKind::Pdf,
            af_wire::inference::InputKind::Audio,
            af_wire::inference::InputKind::Video,
        ]
    );
}

#[test]
fn admin_patch_and_item_shapes_validate_inference_inputs() {
    let base = item_json();
    let mut patch_body = serde_json::json!({
        "metadata": base.get("metadata").expect("metadata"),
        "prices": base.get("prices").expect("prices"),
        "inference": {
            "api": "chat",
            "base_url": "https://api.groq.com/openai/v1",
            "max_output_tokens": 65536,
            "inputs": ["text"]
        }
    });
    let patch_text = patch_body.to_string();
    let patch: AdminModelPatch<'_> = serde_json::from_str(&patch_text).expect("patch body parses");
    patch.validate().expect("patch validates");
    assert_eq!(
        patch.inference.as_ref().expect("inference").inputs,
        vec![af_wire::inference::InputKind::Text]
    );

    patch_body
        .get_mut("inference")
        .and_then(serde_json::Value::as_object_mut)
        .expect("inference object")
        .insert("inputs".into(), serde_json::json!(["image"]));
    let invalid_text = patch_body.to_string();
    let invalid: AdminModelPatch<'_> =
        serde_json::from_str(&invalid_text).expect("text-less body parses");
    invalid.validate().expect_err("text-less inputs refuse");

    let mut with_inputs = item();
    with_inputs.inference = patch.inference;
    let serialized = serde_json::to_value(with_inputs).expect("item serializes");
    assert_eq!(
        serialized.pointer("/inference/inputs"),
        Some(&serde_json::json!(["text"]))
    );
}
