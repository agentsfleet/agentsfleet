//! Native routes, request bounds and the typed failures consumed by both adapters.

use super::*;

// Value: protects=every provider and model shares one estimate, so changing
// either never bypasses the input reservation; seam=the public counter.
#[test]
fn every_text_is_two_utf8_bytes_a_token_rounded_up() {
    for (text, estimate) in [
        ("", 0),
        ("a", 1),
        ("hello world", 6),
        ("🌿", 2),
        ("Cafe\u{301}", 3),
        ("<tool_call>", 6),
    ] {
        assert_eq!(input_tokens(text), estimate, "{text:?}");
    }
}

#[test]
fn native_routes_advertise_tool_support_through_the_sdk() {
    for api in [InferenceApi::Gemini, InferenceApi::Ollama] {
        let value = settings(api);
        let route = routed(&value, 128_000).unwrap();
        assert!(route.supports_tools("configured-model"), "{api:?}");
    }
}

#[test]
fn native_request_encoders_keep_the_explicit_output_allowance() {
    for (api, field) in [
        (InferenceApi::Messages, "/max_tokens"),
        (InferenceApi::Gemini, "/generationConfig/maxOutputTokens"),
        (InferenceApi::Ollama, "/options/num_predict"),
    ] {
        let value = settings(api);
        let route = routed(&value, 128_000).unwrap();
        for streaming in [false, true] {
            let mut request = CompletionRequest::new(Message::user("hello"));
            request.max_tokens = Some(17);
            let encoded = if streaming {
                route.encode_stream("configured-model", request)
            } else {
                route.encode("configured-model", request)
            }
            .unwrap();
            let request = json_request(encoded.request).unwrap();
            assert_eq!(request.uri().host(), Some("inference.example"));
            let body: serde_json::Value = serde_json::from_slice(request.body()).unwrap();
            assert_eq!(body.pointer(field), Some(&serde_json::json!(17)), "{api:?}");
        }
    }
}

#[test]
fn context_admission_reserves_complete_input_before_output() {
    let value = settings(InferenceApi::Chat);
    let route = routed(&value, 128_000).unwrap();
    let request = route
        .bound_output(
            "unknown-tokenizer",
            CompletionRequest::new(Message::user("hello")),
        )
        .unwrap();
    assert_eq!(request.max_tokens, Some(37));
    let route = routed(&value, 100).unwrap();
    let request = CompletionRequest::new(Message::user("large prompt ".repeat(100)));
    let refusal = route
        .bound_output("unknown-tokenizer", request)
        .unwrap_err();
    assert!(refusal.is_invalid_request());
    assert!(!refusal.is_reply_too_large());
    assert!(refusal.to_string().contains("context"));
}

// Value: protects=the input estimate still clamps output and rejects exhausted
// context after switching providers; seam=the real streaming request encoder.
#[test]
fn unrecognized_providers_reserve_input_before_the_remaining_output() {
    let value = settings(InferenceApi::Chat);
    for model in [
        "accounts/fireworks/models/minimax-m3p1-flash",
        "deepseek/model-next",
        "kimi/model-next",
    ] {
        let request = CompletionRequest::new(Message::user("🌿 hello"));
        let route = routed(&value, 128_000).unwrap();
        // Measured as sent: carrying the model's whole output allowance.
        let mut sent = request.clone();
        sent.max_tokens = Some(u64::from(value.max_output_tokens));
        let encoded = route.encode_stream(model, sent).unwrap();
        let body = json_request(encoded.request).unwrap();
        let text = std::str::from_utf8(body.body()).unwrap();
        let input = u32::try_from(input_tokens(text)).unwrap();
        let route = routed(&value, input + 7).unwrap();
        let bounded = route.bound_output(model, request.clone()).unwrap();
        assert_eq!(bounded.max_tokens, Some(7));
        let route = routed(&value, input).unwrap();
        let refusal = route.bound_output(model, request).unwrap_err();
        assert!(refusal.is_invalid_request());
        assert!(refusal.to_string().contains("context"));
    }
}

#[test]
fn an_owned_route_keeps_validated_routing_after_its_input_is_dropped() {
    let route = {
        let value = settings(InferenceApi::Messages);
        routed(&value, 128_000).unwrap()
    };
    assert_eq!(route.base_url(), "https://inference.example/custom/v1");
    assert!(route.supports_tools("configured-model"));
    let encoded = route
        .encode(
            "configured-model",
            CompletionRequest::new(Message::user("hello")),
        )
        .unwrap();
    let request = json_request(encoded.request).unwrap();
    assert_eq!(request.uri().path(), "/custom/v1/messages");
    assert_eq!(route.host(), "inference.example");
}

// Value: a turn has one idle deadline, the embedder's `Timeouts`. The wire
// library's own would end a turn the embedder allowed a longer silence. It
// runs on the wall clock, so no paused clock shows it; clippy refuses a model
// built any other way than `untimed`, and this shows what `untimed` builds.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "compares against the library's own default"
)]
fn a_model_built_untimed_has_the_wire_librarys_own_idle_timer_off() {
    let built = untimed((), ());

    assert_eq!(built, rig_core::Model::new((), ()).with_idle_timeout(None));
    assert_ne!(built, rig_core::Model::new((), ()), "its default is on");
}
