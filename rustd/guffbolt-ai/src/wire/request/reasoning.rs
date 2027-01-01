//! Apply one call's effort after assembling its provider request.

use rig_core::completion::{CompletionRequest, Effort, Reasoning};

use crate::ReasoningEffort;
use crate::wire::Route;

pub(super) fn apply(
    route: &Route,
    effort: Option<ReasoningEffort>,
    mut built: CompletionRequest,
) -> CompletionRequest {
    let Some(effort) = effort else {
        return built;
    };
    let value = match effort {
        ReasoningEffort::Off => Reasoning::Off,
        ReasoningEffort::Minimal => Effort::Minimal.into(),
        ReasoningEffort::Low => Effort::Low.into(),
        ReasoningEffort::Medium => Effort::Medium.into(),
        ReasoningEffort::High => Effort::High.into(),
        ReasoningEffort::XHigh => Effort::XHigh.into(),
        ReasoningEffort::Max => Effort::Max.into(),
    };
    if route.settings().gateway_effort {
        let word = match value {
            Reasoning::Effort(level) => level.as_str(),
            _ => "none",
        };
        // A plain Chat gateway starts with no additional parameters.
        built.additional_params = Some(serde_json::json!({"reasoning_effort": word}));
        built
    } else {
        built.reasoning(value)
    }
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "fixture and encoder failures must fail the test"
)]
mod tests {
    use crate::error::ErrorKind;
    use crate::wire::{Api, Route, json::json_request, request};
    use crate::{Inputs, Message, ReasoningEffort, Request};
    use serde_json::Value;

    fn encode(route: &Route, model: &str, effort: Option<ReasoningEffort>) -> crate::Result<Value> {
        let messages = [Message::user("Check the latest release.")];
        let turn = Request {
            model,
            instructions: "Help with the release.",
            messages: &messages,
            tools: &[],
            cache_key: "release",
            max_output_tokens: Some(256),
            reasoning_effort: effort,
            single_attempt: true,
        };
        let built = request::request(route, Inputs::ALL, &turn)?;
        let body = json_request(route.encode_stream(model, built)?.request)?.into_body();
        serde_json::from_slice(&body).map_err(Into::into)
    }

    #[test]
    fn a_reviewed_chat_gateway_sends_only_the_selected_requests_effort() {
        let route = Route::new(Api::Chat, "https://example.invalid/v1", None, 4096, 8192).unwrap();
        let refused = encode(&route, "deepseek", Some(ReasoningEffort::High)).unwrap_err();
        assert!(matches!(refused.kind(), ErrorKind::Request { .. }));
        let route = route.with_gateway_effort().unwrap();
        for (level, word) in [
            (ReasoningEffort::Minimal, "minimal"),
            (ReasoningEffort::Low, "low"),
            (ReasoningEffort::Medium, "medium"),
            (ReasoningEffort::High, "high"),
            (ReasoningEffort::XHigh, "xhigh"),
            (ReasoningEffort::Max, "max"),
            (ReasoningEffort::Off, "none"),
        ] {
            let body = encode(&route, "deepseek", Some(level)).unwrap();
            assert_eq!(
                body.get("reasoning_effort").and_then(Value::as_str),
                Some(word)
            );
        }
        assert!(
            encode(&route, "deepseek", None)
                .unwrap()
                .get("reasoning_effort")
                .is_none()
        );
    }

    #[test]
    fn the_native_responses_encoder_keeps_effort_and_cache_key() {
        let route = Route::new(
            Api::Responses,
            "https://example.invalid/v1",
            Some("openai"),
            4096,
            8192,
        )
        .unwrap();
        let refusal = route.clone().with_gateway_effort().unwrap_err();
        assert!(matches!(refusal.kind(), ErrorKind::Dialect));
        let body = encode(&route, "gpt-5.4", Some(ReasoningEffort::High)).unwrap();
        assert_eq!(
            body.pointer("/reasoning/effort").and_then(Value::as_str),
            Some("high")
        );
        assert_eq!(
            body.get("prompt_cache_key").and_then(Value::as_str),
            Some("release")
        );
        let refused = encode(&route, "gpt-5.4", Some(ReasoningEffort::Max)).unwrap_err();
        assert!(matches!(refused.kind(), ErrorKind::Request { .. }));
        assert!(
            encode(&route, "gpt-5.4", None)
                .unwrap()
                .get("reasoning")
                .is_none()
        );
    }
}
