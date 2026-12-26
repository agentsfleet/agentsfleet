//! Full HTTP scenarios preserve accounting when semantic evidence is unusable.

use af_wire::decision::{DecisionApi, DecisionInvalid, DecisionOutcome, DecisionPurpose};
use serde_json::{Value, json};

use super::{exchange, fixture, usage};
use fixture::replaced;

type UsageFault = (&'static str, &'static str, Value);

#[tokio::test]
async fn unreadable_accounting_makes_the_answers_unusable() {
    let original = fixture::native_reply();
    for (name, path, replacement) in usage_faults() {
        let fault = (
            name,
            replaced(&original, path, replacement),
            DecisionOutcome::Invalid {
                reason: DecisionInvalid::Usage,
            },
        );
        let (api, goal) = (DecisionApi::Typesafe, DecisionPurpose::Goal);
        exchange(api, fault, None, goal, Some("evaluated-model-1")).await;
    }
}

// Value: protects=a goal check goes on when its provider ships a new version;
// fails_when=an answer is refused for the name it came under; seam=the whole
// HTTP exchange.
#[tokio::test]
async fn an_answer_is_used_whatever_model_name_it_came_under() {
    let original = fixture::native_reply();
    for (name, model, reported) in [
        (
            "another version",
            json!("another-version"),
            Some("another-version"),
        ),
        ("no name", Value::Null, None),
        ("not a name", json!(["requested-model"]), None),
    ] {
        let reply = replaced(&original, "/model", model);
        let (api, goal) = (DecisionApi::Typesafe, DecisionPurpose::Goal);
        let exchanged = (name, reply, fixture::assessment());
        exchange(api, exchanged, Some(usage(api)), goal, reported).await;
    }
}

fn usage_faults() -> [UsageFault; 4] {
    [
        ("missing usage", "/usage", Value::Null),
        ("negative usage", "/usage/input_tokens", json!(-1)),
        (
            "conflicting cache representations",
            "/usage",
            json!({"input_tokens":100,"output_tokens":3,"cached_input_tokens":10,
                "input_tokens_details":{"cached_tokens":20,"cache_write_tokens":10}}),
        ),
        (
            "cache exceeds input",
            "/usage",
            json!({"input_tokens":10,"output_tokens":3,"cached_input_tokens":11}),
        ),
    ]
}
