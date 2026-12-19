//! Every route estimates its own encoded wire from its length, and sends nothing to do so.
use super::*;
use crate::wire::stream::{StreamTurn, TurnControl};
use crate::wire::transport::{HttpTransport, Sender, Sent};
use futures_util::{StreamExt as _, stream};
use rig_core::{
    completion::{ToolAnnotations, ToolDefinition},
    message::{
        AssistantContent, AssistantMessage, CallId, DocumentMediaType, ImageMediaType, ToolName,
        ToolResultContent, UserContent,
    },
};
use serde_json::json;

const LARGE_WINDOW: u32 = 1_000_000;
const APIS: [InferenceApi; 5] = [
    InferenceApi::Chat,
    InferenceApi::Responses,
    InferenceApi::Messages,
    InferenceApi::Gemini,
    InferenceApi::Ollama,
];

/// A transport that records what it is asked to send and never answers.
#[derive(Default)]
struct Physical {
    requests: Mutex<Vec<Request<Bytes>>>,
}

impl Sender for Physical {
    fn send(&self, request: Request<Bytes>) -> Sent {
        self.requests.lock().unwrap().push(request);
        Box::pin(async { Ok(Response::new(stream::pending().boxed())) })
    }
}

fn body() -> CompletionRequest {
    CompletionRequest::new(Message::user("private source 🌿".repeat(96)))
        .preamble("private pinned instructions")
        .max_tokens(37)
}

/// `body` with a tool, a replayed call and its result carrying inline media.
fn prepared() -> CompletionRequest {
    let name = ToolName::new("inspect_file").unwrap();
    let mut request = body();
    request.tools.push(
        ToolDefinition {
            name: name.clone(),
            description: "private schema description".into(),
            parameters: json!({"type":"object","properties":{"path":{"type":"string"}},
            "required":["path"]}),
            annotations: ToolAnnotations::default(),
        }
        .into(),
    );
    request
        .chat_history
        .push(Arc::new(Message::Assistant(AssistantMessage::new(vec![
            AssistantContent::reasoning("private replay thought"),
            AssistantContent::tool_call(
                "call-inspect",
                name.clone(),
                json!({"path":"private-path"}),
            ),
        ]))));
    request.chat_history.push(Arc::new(Message::User {
        content: vec![
            UserContent::tool_result(
                CallId::from_wire("call-inspect"),
                name,
                vec![
                    ToolResultContent::text("private tool result"),
                    ToolResultContent::image_base64(
                        media::PROBE_BASE64,
                        Some(ImageMediaType::PNG),
                        None,
                    ),
                ],
            ),
            UserContent::document_base64(media::PROBE_BASE64, Some(DocumentMediaType::PDF)),
        ],
    }));
    request
}

/// A provider's own origin, where a count endpoint would have been reached.
fn own_origin(api: InferenceApi) -> ModelInference {
    let mut settings = settings(api);
    settings.base_url = match api {
        InferenceApi::Responses => "https://api.openai.com/v1",
        InferenceApi::Messages => "https://api.anthropic.com/v1",
        InferenceApi::Gemini => "https://generativelanguage.googleapis.com",
        InferenceApi::Chat | InferenceApi::Ollama => "https://gateway.example/v1",
    }
    .into();
    settings
}

#[test]
fn every_api_counts_two_bytes_of_its_encoded_wire_a_token() {
    for api in APIS {
        for settings in [settings(api), own_origin(api)] {
            let route = routed(&settings, LARGE_WINDOW).unwrap();
            let request = prepared();
            let encoded = route.encode_stream("model-next", request.clone()).unwrap();
            let bytes = json_request(encoded.request).unwrap().into_body();
            let count = route.input_count("model-next", &request).unwrap();
            assert_eq!(
                count.tokens(),
                u64::try_from(bytes.len().div_ceil(2)).unwrap(),
                "{api:?} at {}",
                settings.base_url
            );
        }
    }
}

#[test]
fn input_that_fills_the_window_refuses_output_and_the_rest_bounds_it() {
    let route = routed(&own_origin(InferenceApi::Responses), 512).unwrap();
    let count = route.input_count("model-next", &body()).unwrap();
    assert!(count.tokens() >= 512);
    assert!(
        route
            .bound_counted_output(body(), &count)
            .unwrap_err()
            .to_string()
            .contains("exhausts")
    );

    let route = routed(&own_origin(InferenceApi::Responses), LARGE_WINDOW).unwrap();
    let count = route.input_count("model-next", &body()).unwrap();
    let bounded = route.bound_counted_output(body(), &count).unwrap();
    assert_eq!(bounded.max_tokens, Some(37));

    let window = u32::try_from(count.tokens()).unwrap() + 5;
    let route = routed(&own_origin(InferenceApi::Responses), window).unwrap();
    let bounded = route.bound_counted_output(body(), &count).unwrap();
    assert_eq!(bounded.max_tokens, Some(5));
}

#[test]
fn counted_stream_uses_the_requests_explicit_model_override() {
    for api in APIS {
        let settings = settings(api);
        let route = routed(&settings, LARGE_WINDOW).unwrap();
        let request = body().model("request-specific-tag");
        let count = route.input_count("request-specific-tag", &request).unwrap();
        let physical = Arc::new(Physical::default());
        let model = route.model(
            "saved-default-tag",
            "private-credential",
            HttpTransport::new(Arc::<Physical>::clone(&physical)),
        );
        let turn = StreamTurn::open_counted(&route, &model, request, count, TurnControl::default())
            .unwrap();
        drop(turn);
        assert!(physical.requests.lock().unwrap().is_empty());
    }
}

#[test]
fn large_base64_media_does_not_inflate_input_token_estimate() {
    let huge = "A".repeat(2 * 1024 * 1024);
    let build_with = |payload: &str| {
        let mut req = prepared();
        req.chat_history.push(Arc::new(Message::User {
            content: vec![
                UserContent::text("describe"),
                UserContent::image_base64(payload, Some(ImageMediaType::JPEG), None),
            ],
        }));
        req.chat_history
            .push(Arc::new(Message::Assistant(AssistantMessage::new(vec![
                AssistantContent::tool_call(
                    "call-img",
                    ToolName::new("inspect_file").unwrap(),
                    json!({"path": "photo.jpg"}),
                ),
            ]))));
        req.chat_history.push(Arc::new(Message::User {
            content: vec![UserContent::tool_result(
                CallId::from_wire("call-img"),
                ToolName::new("inspect_file").unwrap(),
                vec![
                    ToolResultContent::text("attached"),
                    ToolResultContent::image_base64(payload, Some(ImageMediaType::PNG), None),
                ],
            )],
        }));
        req
    };
    let (small_req, huge_req) = (build_with(media::PROBE_BASE64), build_with(&huge));
    for api in APIS {
        let route = routed(&settings(api), 131_072).unwrap();
        let small = route.input_count("model-next", &small_req).unwrap();
        let large = route.input_count("model-next", &huge_req).unwrap();
        assert_eq!(large.tokens(), small.tokens(), "{api:?}");
        assert!(large.tokens() < 10_000, "{api:?}: {}", large.tokens());
        route
            .bound_counted_output(huge_req.clone(), &large)
            .unwrap();
    }
}
