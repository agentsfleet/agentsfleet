//! Full HTTP scenarios preserve accounting when semantic evidence is unusable.

use af_wire::decision::{DecisionApi, DecisionInvalid, DecisionOutcome, DecisionPurpose};
use serde_json::{Value, json};

use super::{exchange, fixture, usage};
use fixture::replaced;

type MetadataFault = (
    &'static str,
    &'static str,
    Value,
    DecisionInvalid,
    bool,
    Option<&'static str>,
);

#[tokio::test]
async fn every_protocol_keeps_model_identity_and_unknown_accounting_in_intent_results() {
    let original = fixture::native_reply();
    for (name, path, replacement, reason, known, reported_model) in metadata_faults() {
        let fault = (
            name,
            replaced(&original, path, replacement),
            DecisionOutcome::Invalid { reason },
        );
        exchange(
            DecisionApi::Typesafe,
            fault,
            known.then(|| usage(DecisionApi::Typesafe)),
            DecisionPurpose::Goal,
            reported_model,
        )
        .await;
    }
}

fn metadata_faults() -> [MetadataFault; 6] {
    [
        (
            "unreviewed model",
            "/model",
            json!("unreviewed-model"),
            DecisionInvalid::Model,
            true,
            Some("unreviewed-model"),
        ),
        (
            "missing model",
            "/model",
            Value::Null,
            DecisionInvalid::Model,
            true,
            None,
        ),
        usage_fault("missing usage", "/usage", Value::Null),
        usage_fault("negative usage", "/usage/input_tokens", json!(-1)),
        usage_fault(
            "conflicting cache representations",
            "/usage",
            json!({"input_tokens":100,"output_tokens":3,"cached_input_tokens":10,
                "input_tokens_details":{"cached_tokens":20,"cache_write_tokens":10}}),
        ),
        usage_fault(
            "cache exceeds input",
            "/usage",
            json!({"input_tokens":10,"output_tokens":3,"cached_input_tokens":11}),
        ),
    ]
}

const fn usage_fault(name: &'static str, path: &'static str, value: Value) -> MetadataFault {
    (
        name,
        path,
        value,
        DecisionInvalid::Usage,
        false,
        Some("evaluated-model-1"),
    )
}
