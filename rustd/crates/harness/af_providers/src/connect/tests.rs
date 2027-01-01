#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use af_wire::run::RunPayload;

use super::{Connect as _, Connector};
use af_wire::inference::{InferenceApi, ModelInference};
use af_wire::reasoning::Effort;

/// A key no rendering may show.
const KEY: &str = "sk-never-printed";
/// The instant every run here is stamped with: one millisecond past the epoch.
const AT: &str = "1970-01-01T00:00:00.001Z";

/// A run naming `provider`, with [`KEY`].
fn payload(provider: &str) -> RunPayload<'static> {
    let document = serde_json::json!({
        "run_id": "run-1", "fencing_token": 1, "run_expires_at": AT,
        "event": {"turn_id": "e", "fleet_id": "f", "workspace_id": "w", "actor": "a",
            "event_type": "chat", "request_json": "{}", "created_at": AT},
        "policy": {"model_context_tokens": 200_000,"network_policy": {"allow": []},
            "tools": [], "secrets_map": null, "mintable": [], "provider": provider,
            "api_key": KEY, "inference_host": "", "base_url": null, "repository_binding": null,
            "context": {"memory_checkpoint_every": 0,
                "stage_chunk_threshold": 0.75, "model": "m", "context_cap_tokens": 200_000}},
        "name": "fleet", "history": [], "resume_park": false, "resume_from_checkpoint": false, "inputs_waiting": true,
        "owner": {"kind": "fleet", "fleet_id": "f"}
    });
    let text: &'static str = Box::leak(document.to_string().into_boxed_str());
    serde_json::from_str(text).unwrap()
}

fn configured(api: InferenceApi) -> RunPayload<'static> {
    let mut run = payload("workspace-provider");
    run.policy.inference = Some(ModelInference {
        api,
        base_url: "https://models.example.com/v1".into(),
        dialect: None,
        max_output_tokens: 1234,
        max_input_tokens: None,
        inputs: af_wire::inference::default_inputs(),
    });
    run
}

#[test]
fn should_refuse_missing_or_invalid_settings_before_connecting() {
    let connector = Connector::new().unwrap();
    let absent = payload("unconfigured");
    assert_eq!(
        connector
            .admit(&absent.policy)
            .unwrap_err()
            .unhosted_provider(),
        Some("unconfigured")
    );
    assert_eq!(
        connector.connect(&absent).unwrap_err().unhosted_provider(),
        Some("unconfigured")
    );
    for base in [
        "http://models.example.com",
        "https://127.0.0.1",
        "https://[::1]",
    ] {
        let mut run = configured(InferenceApi::Chat);
        run.policy.inference.as_mut().unwrap().base_url = base.into();
        assert!(connector.admit(&run.policy).is_err());
        assert_eq!(
            connector.connect(&run).unwrap_err().code(),
            af_core::error_code::AGENTSFLEET_INVALID_CONFIG
        );
    }
}

#[test]
fn should_connect_every_explicit_api_and_never_print_the_key() {
    let connector = Connector::new().unwrap();
    for api in [
        InferenceApi::Chat,
        InferenceApi::Responses,
        InferenceApi::Messages,
        InferenceApi::Gemini,
        InferenceApi::Ollama,
    ] {
        let run = configured(api);
        connector.admit(&run.policy).unwrap();
        let rendered = format!("{:?}", connector.connect(&run).unwrap());
        assert!(rendered.contains(&format!("{api:?}")), "{rendered}");
        assert!(!rendered.contains(KEY), "{rendered}");
    }
}

#[test]
fn only_reviewed_chat_endpoints_accept_explicit_gateway_effort() {
    let connector = Connector::new().unwrap();
    let mut chat = configured(InferenceApi::Chat);
    chat.policy.reasoning_effort = Some(Effort::High);
    let unsupported = connector.admit(&chat.policy).unwrap_err();
    assert_eq!(
        unsupported.code(),
        af_core::error_code::AGENTSFLEET_INVALID_CONFIG
    );
    assert_eq!(
        connector.connect(&chat).unwrap_err().detail(),
        unsupported.detail()
    );

    chat.policy.provider = "blazeinfer".into();
    chat.policy.context.model = "deepseek-ai/deepseek-v4.1-flash-1214".into();
    chat.policy.inference.as_mut().unwrap().base_url = "https://blaze.e2enetworks.net/v1".into();
    connector.admit(&chat.policy).unwrap();
    connector.connect(&chat).unwrap();

    chat.policy.reasoning_effort = Some(Effort::Off);
    assert_eq!(
        connector.admit(&chat.policy).unwrap_err().detail(),
        unsupported.detail()
    );
}

#[test]
fn responses_admission_requires_a_dialect_that_can_encode_the_effort() {
    let connector = Connector::new().unwrap();
    let mut run = configured(InferenceApi::Responses);
    run.policy.context.model = "gpt-5.4".into();
    run.policy.reasoning_effort = Some(Effort::High);
    assert!(
        connector
            .admit(&run.policy)
            .unwrap_err()
            .is_unsupported_effort()
    );
    assert!(connector.connect(&run).unwrap_err().is_unsupported_effort());

    run.policy.inference.as_mut().unwrap().dialect = Some("openai".into());
    run.policy.reasoning_effort = Some(Effort::Max);
    assert!(
        connector
            .admit(&run.policy)
            .unwrap_err()
            .is_unsupported_effort()
    );
    run.policy.reasoning_effort = Some(Effort::High);
    connector.admit(&run.policy).unwrap();
    connector.connect(&run).unwrap();
}

#[test]
fn admission_checks_model_specific_effort_on_named_chat_and_native_routes() {
    let connector = Connector::new().unwrap();
    for (api, dialect, model, accepted, refused) in [
        (
            InferenceApi::Chat,
            Some("openai"),
            "gpt-5.4",
            Effort::High,
            Effort::Max,
        ),
        (
            InferenceApi::Chat,
            Some("openai"),
            "gpt-4o",
            Effort::Off,
            Effort::High,
        ),
        (
            InferenceApi::Messages,
            None,
            "claude-sonnet-4-6",
            Effort::High,
            Effort::Minimal,
        ),
        (
            InferenceApi::Gemini,
            None,
            "gemini-3-pro-preview",
            Effort::High,
            Effort::Max,
        ),
        (
            InferenceApi::Ollama,
            None,
            "gpt-oss:20b",
            Effort::High,
            Effort::Minimal,
        ),
    ] {
        let mut run = configured(api);
        run.policy.context.model = model.into();
        run.policy.inference.as_mut().unwrap().dialect = dialect.map(str::to_owned);
        run.policy.reasoning_effort = Some(refused);
        let error = connector.admit(&run.policy).unwrap_err();
        assert!(error.is_unsupported_effort(), "{api:?} {model}: {error}");
        run.policy.reasoning_effort = Some(accepted);
        connector.admit(&run.policy).unwrap();
    }
}

#[test]
fn should_reject_unknown_dialects_and_output_limits_above_context() {
    let connector = Connector::new().unwrap();
    let mut run = configured(InferenceApi::Messages);
    run.policy.inference.as_mut().unwrap().dialect = Some("unknown".into());
    assert!(connector.admit(&run.policy).is_err());
    run.policy.inference.as_mut().unwrap().dialect = None;
    run.policy.inference.as_mut().unwrap().max_output_tokens = 200_001;
    assert_eq!(
        connector.connect(&run).unwrap_err().code(),
        af_core::error_code::AGENTSFLEET_INVALID_CONFIG
    );
}

#[test]
fn connected_model_reflects_policy_inputs_intersected_with_wire() {
    use af_wire::inference::InputKind;
    use guffbolt_ai::{Inputs, Kind};

    let connector = Connector::new().unwrap();
    let mut text_only = configured(InferenceApi::Chat);
    text_only.policy.inference.as_mut().unwrap().inputs = vec![InputKind::Text];
    assert_eq!(
        connector.connect(&text_only).unwrap().inputs(),
        Inputs::TEXT
    );

    let mut messages = configured(InferenceApi::Messages);
    messages.policy.inference.as_mut().unwrap().inputs = vec![
        InputKind::Text,
        InputKind::Image,
        InputKind::Pdf,
        InputKind::Audio,
    ];
    let connected = connector.connect(&messages).unwrap();
    assert_eq!(
        connected.inputs(),
        Inputs::TEXT_AND_IMAGE.with(Kind::Pdf),
        "Messages drops unsupported audio from effective inputs"
    );
}
