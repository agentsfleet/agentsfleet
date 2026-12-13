//! Unit proofs for hybrid `OpenAI` status classification, action parsing, and vector formatting.

use std::time::Duration;

use af_crypto::secret::SecretString;
use http::StatusCode;

use super::openai::{
    EMBEDDING_DIM, ReconcileAction, classify_status, embed_batch, format_vector, parse_actions,
};
use crate::backend::hybrid::{DEFAULT_EMBED_MODEL, DEFAULT_LLM_MODEL, HybridConfig};

#[test]
fn classify_status_maps_retryability_without_leaking_body() {
    assert!(matches!(classify_status(StatusCode::OK), Ok(())));
    for (status, code, retryable) in [
        (StatusCode::UNAUTHORIZED, "unauthorized", false),
        (StatusCode::FORBIDDEN, "unauthorized", false),
        (StatusCode::TOO_MANY_REQUESTS, "unavailable", true),
        (StatusCode::SERVICE_UNAVAILABLE, "unavailable", true),
        (StatusCode::BAD_REQUEST, "bad_response", false),
    ] {
        let err = classify_status(status).err();
        assert_eq!(
            err.as_ref().map(|e| (e.code(), e.is_retryable())),
            Some((code, retryable))
        );
    }
}

#[test]
fn parse_actions_handles_fenced_json_and_bounds_indices() {
    let raw = "```json\n{\"actions\":[\
        {\"op\":\"ADD\",\"text\":\"Staging is in eu-west.\"},\
        {\"op\":\"UPDATE\",\"id\":0,\"text\":\"Staging moved to us-east.\"},\
        {\"op\":\"UPDATE\",\"id\":99,\"text\":\"Out of range\"},\
        {\"op\":\"DELETE\",\"id\":1},\
        {\"op\":\"NONE\"}\
    ]}\n```";
    let parsed = parse_actions(raw, 2);
    assert_eq!(
        parsed.ok(),
        Some(vec![
            ReconcileAction::Add {
                text: "Staging is in eu-west.".to_owned(),
            },
            ReconcileAction::Update {
                index: 0,
                text: "Staging moved to us-east.".to_owned(),
            },
            ReconcileAction::Delete { index: 1 },
        ])
    );
    assert_eq!(parse_actions("   ", 0).ok(), Some(Vec::new()));
    assert_eq!(
        parse_actions("not-json", 0).err().map(|e| e.code()),
        Some("bad_response")
    );
}

#[test]
fn format_vector_rejects_wrong_dimension_and_non_finite_values() {
    assert_eq!(
        format_vector(&[0.0_f32; 4]).err().map(|e| e.code()),
        Some("bad_response")
    );
    let mut bad = vec![0.0_f32; EMBEDDING_DIM];
    if let Some(slot) = bad.first_mut() {
        *slot = f32::NAN;
    }
    assert_eq!(
        format_vector(&bad).err().map(|e| e.code()),
        Some("bad_response")
    );
    let ok = vec![0.5_f32; EMBEDDING_DIM];
    let formatted = format_vector(&ok);
    assert!(
        formatted
            .as_ref()
            .is_ok_and(|s| s.starts_with("[0.5,") && s.ends_with(']'))
    );
}

#[tokio::test]
async fn embed_batch_short_circuits_empty_input() {
    #[expect(
        clippy::disallowed_methods,
        reason = "client is never used because empty input short-circuits before HTTP"
    )]
    let client = reqwest::Client::new();
    let cfg = HybridConfig {
        openai_base_url: "http://127.0.0.1:1/v1".to_owned(),
        llm_model: DEFAULT_LLM_MODEL.to_owned(),
        embed_model: DEFAULT_EMBED_MODEL.to_owned(),
        recall_timeout: Duration::from_secs(1),
        ingest_timeout: Duration::from_secs(1),
    };
    let key = SecretString::new("unused".to_owned());
    let res = embed_batch(&client, &cfg, &key, &[], Duration::from_secs(1)).await;
    assert_eq!(res.ok(), Some(Vec::new()));
}

#[test]
fn default_llm_model_uses_active_nano_tier() {
    assert_eq!(DEFAULT_LLM_MODEL, "gpt-5.4-nano");
    assert_eq!(DEFAULT_EMBED_MODEL, "text-embedding-3-small");
}
