//! Policy shapes as the derived schema and the wire carry them.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_wire::inference::{
    INPUTS_DUPLICATE, INPUTS_MISSING_TEXT, InferenceApi, InputKind, ModelInference,
    UNKNOWN_INPUT_KIND,
};
use af_wire::policy::{HttpEgress, NetworkPolicy};
use garde::Validate as _;

/// The stage fraction is published as what the parser enforces: a fraction of
/// the context window, 0 to 1, so a reader never writes a percentage.
#[cfg(feature = "openapi")]
#[test]
fn test_the_published_stage_chunk_threshold_is_a_unit_fraction() {
    let schema = serde_json::to_value(
        <af_wire::policy::ContextBudget<'_> as utoipa::PartialSchema>::schema(),
    )
    .expect("the derived schema serializes");
    let bound = |name: &str| {
        schema
            .pointer(&format!("/properties/stage_chunk_threshold/{name}"))
            .and_then(serde_json::Value::as_f64)
    };

    assert_eq!(
        (bound("minimum"), bound("maximum")),
        (Some(0.0), Some(1.0)),
        "{schema}"
    );
}

// Value: protects=a policy that names no scope keeps restricted HTTP destinations;
// fails_when=an omitted setting widens access or a misspelled mode is accepted.
#[test]
fn http_destination_scope_defaults_and_round_trips() {
    let payload = serde_json::json!({});
    let encoded = payload.to_string();
    let restricted: NetworkPolicy = serde_json::from_str(&encoded).expect("bare payload");
    assert_eq!(restricted.http_egress, HttpEgress::Restricted);
    assert!(!restricted.package_manager_domains);
    for mode in [HttpEgress::Restricted, HttpEgress::Public] {
        let payload = serde_json::json!({"http_egress":mode,"package_manager_domains":true});
        let encoded = payload.to_string();
        let policy: NetworkPolicy = serde_json::from_str(&encoded).expect("HTTP policy");
        assert_eq!(policy.http_egress, mode);
        assert!(policy.package_manager_domains);
        assert_eq!(serde_json::to_value(policy).expect("round trip"), payload);
    }
    let invalid = serde_json::json!({"http_egress":"unknown"});
    let encoded = invalid.to_string();
    let error = serde_json::from_str::<NetworkPolicy>(&encoded).expect_err("unknown mode");
    assert_eq!(error.classify(), serde_json::error::Category::Data);
    assert_eq!(error.line(), 1);
    assert_eq!(
        error.column(),
        encoded.find("unknown").expect("mode") + "unknown".len() + 1
    );
}

#[test]
fn settings_without_inputs_read_text_and_image() {
    let encoded = serde_json::json!({
        "api": "chat",
        "base_url": "https://models.example.com/v1",
        "max_output_tokens": 8192
    })
    .to_string();
    let settings: ModelInference = serde_json::from_str(&encoded).expect("bare inference settings");
    assert_eq!(settings.api, InferenceApi::Chat);
    assert_eq!(settings.inputs, vec![InputKind::Text, InputKind::Image]);
    settings.validate().expect("default inputs validate");

    let serialized = serde_json::to_value(&settings).expect("default inputs serialize");
    assert!(
        serialized.get("inputs").is_none(),
        "default [text, image] stays omitted on the wire: {serialized}"
    );
}

#[test]
fn model_inference_inputs_round_trip_and_refuse_invalid_lists() {
    let all = serde_json::json!({
        "api": "gemini",
        "base_url": "https://generativelanguage.googleapis.com",
        "max_output_tokens": 65_536,
        "inputs": ["text", "image", "pdf", "audio", "video"]
    });
    let parsed: ModelInference = serde_json::from_value(all.clone()).expect("all five kinds");
    parsed.validate().expect("all five kinds validate");
    assert_eq!(
        parsed.inputs,
        vec![
            InputKind::Text,
            InputKind::Image,
            InputKind::Pdf,
            InputKind::Audio,
            InputKind::Video,
        ]
    );
    assert_eq!(serde_json::to_value(&parsed).expect("serialize"), all);

    let unknown_err = serde_json::from_value::<ModelInference>(serde_json::json!({
        "api": "chat",
        "base_url": "https://models.example.com/v1",
        "max_output_tokens": 4096,
        "inputs": ["text", "hologram"]
    }))
    .expect_err("unknown kind refuses")
    .to_string();
    assert!(unknown_err.contains(UNKNOWN_INPUT_KIND), "{unknown_err}");
    assert!(!unknown_err.contains("hologram"), "{unknown_err}");

    for (inputs, marker) in [
        (vec![InputKind::Text, InputKind::Text], INPUTS_DUPLICATE),
        (vec![InputKind::Image], INPUTS_MISSING_TEXT),
        (vec![], INPUTS_MISSING_TEXT),
    ] {
        let candidate = ModelInference {
            api: InferenceApi::Chat,
            base_url: "https://models.example.com/v1".into(),
            dialect: None,
            max_output_tokens: 4096,
            max_input_tokens: None,
            inputs,
        };
        let report = candidate.validate().expect_err("invalid inputs refuse");
        assert!(report.to_string().contains(marker), "{report}");
    }
}
