//! Counting crosses the physical HTTP seam without generating a model response.
use super::*;
use crate::wire::stream::TurnControl;
use crate::wire::transport::{Body, HttpTransport, Send, SendError, Sent};
use futures_util::{StreamExt as _, stream};

mod payloads;
mod unsupported;

const LARGE_WINDOW: u32 = 1_000_000;
const REPLY_CAP: usize = 16 * 1024;

struct Physical {
    requests: Mutex<Vec<Request<Bytes>>>,
    status: u16,
    body: Option<Bytes>,
    fail: bool,
}

impl Send for Physical {
    fn send(&self, request: Request<Bytes>) -> Sent {
        self.requests.lock().unwrap().push(request);
        let body = self.body.clone();
        let status = self.status;
        let fail = self.fail;
        Box::pin(async move {
            if fail {
                return Err(SendError::Failed(Box::new(std::io::Error::other(
                    "count disconnected",
                ))));
            }
            let body: Body = body.map_or_else(
                || stream::pending().boxed(),
                |body| stream::once(async { Ok(body) }).boxed(),
            );
            Ok(Response::builder().status(status).body(body).unwrap())
        })
    }
}

fn physical(status: u16, body: Option<&str>, fail: bool) -> Arc<Physical> {
    Arc::new(Physical {
        requests: Mutex::default(),
        status,
        body: body.map(|body| Bytes::copy_from_slice(body.as_bytes())),
        fail,
    })
}

fn native(api: InferenceApi) -> ModelInference {
    let mut settings = settings(api);
    settings.base_url = match api {
        InferenceApi::Responses => "https://api.openai.com/v1",
        InferenceApi::Messages => "https://api.anthropic.com/v1",
        InferenceApi::Gemini => "https://generativelanguage.googleapis.com",
        _ => "https://gateway.example/v1",
    }
    .into();
    settings
}

/// A prompt whose byte estimate passes 70% of the 512-token windows below.
fn body() -> CompletionRequest {
    CompletionRequest::new(Message::user("private source 🌿".repeat(96)))
        .preamble("private pinned instructions")
        .max_tokens(37)
}

#[tokio::test]
async fn native_count_uses_the_prepared_request_and_authorized_route() {
    for (api, path, field, key_header) in [
        (
            InferenceApi::Responses,
            "/v1/responses/input_tokens",
            "input_tokens",
            AUTHORIZATION_HEADER,
        ),
        (
            InferenceApi::Messages,
            "/v1/messages/count_tokens",
            "input_tokens",
            API_KEY_HEADER,
        ),
        (
            InferenceApi::Gemini,
            "/v1beta/models/model-next:countTokens",
            "totalTokens",
            "x-goog-api-key",
        ),
    ] {
        let settings = native(api);
        let route = routed(&settings, 512).unwrap();
        let reply = serde_json::json!({field:123}).to_string();
        let physical = physical(200, Some(&reply), false);
        let transport = HttpTransport::new(Arc::<Physical>::clone(&physical));
        let count = route
            .confirm_input(
                "model-next",
                "private-credential",
                &body(),
                &transport,
                &TurnControl::default(),
            )
            .await
            .unwrap();
        assert_eq!(count.tokens(), 123);
        assert_eq!(count.method(), "provider_count");
        let bounded = route.bound_counted_output(body(), &count).unwrap();
        assert_eq!(bounded.max_tokens, Some(37));
        let requests = physical.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let sent = requests.first().unwrap();
        assert_eq!(sent.uri().path(), path);
        assert_eq!(sent.uri().query(), None);
        assert!(sent.headers().contains_key(key_header));
        assert!(!format!("{sent:?}{count:?}").contains("private-credential"));
        let encoded: serde_json::Value = serde_json::from_slice(sent.body()).unwrap();
        let text = encoded.to_string();
        assert!(text.contains("private pinned instructions"));
        assert!(text.contains("private source"));
        assert!(encoded.get("max_tokens").is_none());
        assert!(encoded.get("max_output_tokens").is_none());
    }
}

#[tokio::test]
async fn ordinary_turns_and_other_provider_routes_never_send_count_requests() {
    for api in [
        InferenceApi::Chat,
        InferenceApi::Responses,
        InferenceApi::Messages,
        InferenceApi::Gemini,
        InferenceApi::Ollama,
    ] {
        let settings = settings(api);
        let route = routed(&settings, 512).unwrap();
        let physical = physical(200, Some("{}"), false);
        let transport = HttpTransport::new(Arc::<Physical>::clone(&physical));
        let count = route
            .confirm_input(
                "model-next",
                "private-credential",
                &body(),
                &transport,
                &TurnControl::default(),
            )
            .await
            .unwrap();
        assert_eq!(count.method(), "o200k_proxy_estimate");
        assert!(physical.requests.lock().unwrap().is_empty());
    }
    let settings = native(InferenceApi::Responses);
    let route = routed(&settings, LARGE_WINDOW).unwrap();
    let physical = physical(200, Some("{}"), false);
    let count = route
        .confirm_input(
            "model-next",
            "private-credential",
            &body(),
            &HttpTransport::new(Arc::<Physical>::clone(&physical)),
            &TurnControl::default(),
        )
        .await
        .unwrap();
    assert_eq!(count.method(), "byte_estimate");
    assert_eq!(
        count.tokens(),
        u64::try_from(route.input_bytes("model-next", &body()).unwrap().len() / 4).unwrap()
    );
    assert!(physical.requests.lock().unwrap().is_empty());
}

// Value: the provider's own origin counts natively only in its own dialect;
// another dialect at that origin is estimated and sends nothing.
#[tokio::test]
async fn a_native_origin_counts_only_in_its_own_dialect() {
    for (api, dialect, method) in [
        (InferenceApi::Messages, "anthropic", "provider_count"),
        (InferenceApi::Messages, "minimax", "o200k_proxy_estimate"),
    ] {
        let mut settings = native(api);
        settings.dialect = Some(dialect.into());
        let route = routed(&settings, 512).unwrap();
        let physical = physical(200, Some(r#"{"input_tokens":123}"#), false);
        let count = route
            .confirm_input(
                "model-next",
                "private-credential",
                &body(),
                &HttpTransport::new(Arc::<Physical>::clone(&physical)),
                &TurnControl::default(),
            )
            .await
            .unwrap();
        assert_eq!(count.method(), method, "{dialect}");
        let sent = physical.requests.lock().unwrap().len();
        assert_eq!(sent, usize::from(method == "provider_count"), "{dialect}");
    }
}

#[tokio::test]
async fn native_count_starts_at_seventy_percent_of_the_input_window() {
    let settings = native(InferenceApi::Responses);
    let route = routed(&settings, LARGE_WINDOW).unwrap();
    let model = "model-next";
    let padded = |padding| {
        CompletionRequest::new(Message::user(format!(
            "{}{}",
            "private source 🌿".repeat(96),
            "a".repeat(padding)
        )))
        .max_tokens(37)
    };
    let initial = route.input_bytes(model, &padded(0)).unwrap().len();
    // Every seven estimated tokens makes the 70% point an integral window size.
    let bytes_at_threshold = initial.div_ceil(28) * 28;
    let request = padded(bytes_at_threshold - initial);
    assert_eq!(
        route.input_bytes(model, &request).unwrap().len(),
        bytes_at_threshold
    );
    let window = u32::try_from(bytes_at_threshold / 28 * 10).unwrap();
    for (capacity, method, sends) in [
        (window + 1, "byte_estimate", 0),
        (window, "provider_count", 1),
    ] {
        let physical = physical(200, Some(r#"{"input_tokens":123}"#), false);
        let transport = HttpTransport::new(Arc::<Physical>::clone(&physical));
        let route = routed(&settings, capacity).unwrap();
        let count = route
            .confirm_input(
                model,
                "private-credential",
                &request,
                &transport,
                &TurnControl::default(),
            )
            .await
            .unwrap();
        assert_eq!(count.method(), method);
        assert_eq!(physical.requests.lock().unwrap().len(), sends);
    }
}

#[tokio::test]
async fn malformed_missing_zero_and_failed_counts_never_become_zero_or_retry() {
    let settings = native(InferenceApi::Responses);
    let route = routed(&settings, 512).unwrap();
    for (status, body, fail) in [
        (200, "{}", false),
        (200, "{", false),
        (200, "{\"input_tokens\":0}", false),
        (200, "{\"input_tokens\":-1}", false),
        (200, "{\"input_tokens\":1.5}", false),
        (200, "{\"input_tokens\":\"123\"}", false),
        (401, "private provider refusal", false),
        (429, "private provider refusal", false),
        (500, "private provider refusal", false),
        (200, "{}", true),
    ] {
        let physical = physical(status, Some(body), fail);
        let error = route
            .confirm_input(
                "model-next",
                "private-credential",
                &self::body(),
                &HttpTransport::new(Arc::<Physical>::clone(&physical)),
                &TurnControl::default(),
            )
            .await
            .unwrap_err();
        assert_eq!(physical.requests.lock().unwrap().len(), 1);
        assert!(!format!("{error:?}{error}").contains("private provider refusal"));
        assert!(!error.is_invalid_request());
    }
}

#[tokio::test(start_paused = true)]
async fn count_deadline_and_cancellation_stop_admission_without_resending() {
    let settings = native(InferenceApi::Responses);
    let route = routed(&settings, 512).unwrap();
    let physical = physical(200, None, false);
    let transport = HttpTransport::new(Arc::<Physical>::clone(&physical));
    let error = route
        .confirm_input(
            "model-next",
            "private-credential",
            &body(),
            &transport,
            &TurnControl::default(),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("deadline"));
    assert_eq!(physical.requests.lock().unwrap().len(), 1);
    let control = TurnControl::default();
    control.cancellation.cancel();
    let error = route
        .confirm_input(
            "model-next",
            "private-credential",
            &body(),
            &transport,
            &control,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("cancelled"));
    assert_eq!(physical.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn oversized_counts_and_exhausted_native_input_refuse_output() {
    let settings = native(InferenceApi::Responses);
    let route = routed(&settings, 512).unwrap();
    let huge = " ".repeat(REPLY_CAP + 1);
    let physical = physical(200, Some(&huge), false);
    let error = route
        .confirm_input(
            "model-next",
            "private-credential",
            &body(),
            &HttpTransport::new(physical),
            &TurnControl::default(),
        )
        .await
        .unwrap_err();
    assert!(error.is_reply_too_large());
    let physical = self::physical(200, Some("{\"input_tokens\":512}"), false);
    let count = route
        .confirm_input(
            "model-next",
            "private-credential",
            &body(),
            &HttpTransport::new(physical),
            &TurnControl::default(),
        )
        .await
        .unwrap();
    assert!(
        route
            .bound_counted_output(body(), &count)
            .unwrap_err()
            .to_string()
            .contains("exhausts")
    );
}
