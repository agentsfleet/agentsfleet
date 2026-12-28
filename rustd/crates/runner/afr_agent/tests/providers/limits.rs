//! Persisted output ceilings share the context window with the complete prompt.

use af_providers::{Connect as _, Connector, Provider};
use af_wire::inference::{InferenceApi, ModelInference};
use futures_util::StreamExt as _;
use guffbolt::{Message, Request};

use super::support::{Fake, payload, wires::Wire};

const CONTEXT: u32 = 32_768;
const MODEL: &str = "workspace/configured-model";

/// What the runtime estimates a sent body at: window bounds hold in the
/// estimator's tokens, which are not the body's bytes.
fn estimated(raw: &[u8]) -> u64 {
    guffbolt_ai::wire::input_tokens(std::str::from_utf8(raw).unwrap()) as u64
}

fn provider(fake: &Fake, wire: Wire, budget: u32) -> Box<Provider> {
    let mut run = payload(&wire.provider(), &[], "hello");
    run.policy.context.context_cap_tokens = budget;
    run.policy.inference = Some(ModelInference {
        api: match wire {
            Wire::Chat => InferenceApi::Chat,
            Wire::Messages => InferenceApi::Messages,
            Wire::Responses => InferenceApi::Responses,
        },
        base_url: format!("{}/v1", fake.base),
        dialect: None,
        max_output_tokens: CONTEXT,
        max_input_tokens: None,
        inputs: af_wire::inference::default_inputs(),
    });
    // The run wire carries the saved physical limit separately from its operating budget.
    let mut document = serde_json::to_value(&run).unwrap();
    document["policy"]["model_context_tokens"] = CONTEXT.into();
    let encoded = document.to_string();
    let run = serde_json::from_str(&encoded).unwrap();
    Connector::with_client(fake.client.clone())
        .connect(&run)
        .unwrap()
}

const fn request(messages: &[Message]) -> Request<'_> {
    Request {
        model: MODEL,
        instructions: "Use the complete conversation.",
        messages,
        tools: &[],
        cache_key: "fleet-context-proof",
        max_output_tokens: None,
        reasoning_effort: None,
        single_attempt: false,
    }
}

#[tokio::test]
async fn output_shares_the_saved_window_with_the_first_and_growing_prompts() {
    for wire in Wire::ALL {
        let mut fake = Fake::serve(vec![wire.answer("one"), wire.answer("two")]).await;
        let provider = provider(&fake, wire, CONTEXT);
        let mut messages = vec![Message::user("hello")];
        for _ in 0..2 {
            let chunks: Vec<_> = provider.stream(request(&messages)).collect().await;
            assert!(chunks.iter().all(Result::is_ok), "{wire:?}: {chunks:?}");
            messages.push(Message::user("more context ".repeat(100)));
        }
        let seen = fake.seen();
        assert_eq!(seen.len(), 2);
        let limits: Vec<_> = seen
            .iter()
            .map(|seen| {
                let cap = output(&seen.body);
                assert!(cap > 0 && cap + estimated(&seen.raw) <= u64::from(CONTEXT));
                cap
            })
            .collect();
        assert!(limits[1] < limits[0], "{wire:?}: {limits:?}");
    }
}

#[tokio::test]
async fn a_prompt_that_exhausts_context_never_reaches_the_provider() {
    for wire in Wire::ALL {
        let mut fake = Fake::serve(vec![wire.answer("unused")]).await;
        let provider = provider(&fake, wire, CONTEXT);
        // One estimated token per "xyz ", so the prompt alone fills the window.
        let messages = [Message::user("xyz ".repeat(CONTEXT as usize))];
        let chunks: Vec<_> = provider.stream(request(&messages)).collect().await;
        let [Err(failure)] = chunks.as_slice() else {
            panic!("{wire:?}: {chunks:?}")
        };
        assert!(failure.detail().contains("inference settings"));
        assert_eq!(failure.failure_class(), None);
        assert!(fake.seen().is_empty());
        assert_eq!(fake.connections(), 0);
    }
}

fn output(body: &serde_json::Value) -> u64 {
    body["max_output_tokens"]
        .as_u64()
        .or_else(|| body["max_tokens"].as_u64())
        .or_else(|| body["max_completion_tokens"].as_u64())
        .unwrap()
}

// Value: protects=fleet operating budgets cannot replace physical model limits;
// fails_when=small budgets reject admission or large budgets exceed saved context;
// why_new=existing runtime tests use identical model and operating windows;
// seam=none; no_claim=external provider acceptance (local HTTP fixture).
#[tokio::test]
async fn a_smaller_fleet_budget_preserves_the_saved_model_window() {
    assert_operating_budget(8192).await;
}

// Value: protects=saved context remains a hard bound under an authored override;
// fails_when=a larger fleet budget permits output beyond the model window;
// why_new=existing runtime tests do not exercise an oversized authored budget;
// seam=none; no_claim=external provider acceptance (local HTTP fixture).
#[tokio::test]
async fn a_larger_fleet_budget_cannot_expand_the_saved_model_window() {
    assert_operating_budget(65_536).await;
}

async fn assert_operating_budget(budget: u32) {
    for wire in Wire::ALL {
        let mut fake = Fake::serve(vec![wire.answer("bounded")]).await;
        let provider = provider(&fake, wire, budget);
        let messages = [Message::user("hello")];
        let chunks: Vec<_> = provider.stream(request(&messages)).collect().await;
        assert!(chunks.iter().all(Result::is_ok), "{wire:?}: {chunks:?}");
        let seen = fake.seen();
        assert_eq!(seen.len(), 1);
        let output = output(&seen[0].body);
        assert!(output > 0, "{wire:?}");
        assert!(
            output + estimated(&seen[0].raw) <= u64::from(CONTEXT),
            "{wire:?}: output {output}, input {} exceeds the physical context",
            estimated(&seen[0].raw)
        );
        if budget < CONTEXT {
            assert!(
                output > u64::from(budget),
                "{wire:?}: operating cap is not a physical limit"
            );
        }
    }
}
