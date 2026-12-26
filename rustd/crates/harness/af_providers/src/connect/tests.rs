#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use af_wire::run::RunPayload;

use super::{Connect as _, Connector};
use af_wire::inference::{InferenceApi, ModelInference};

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
    ] {
        let run = configured(api);
        connector.admit(&run.policy).unwrap();
        let rendered = format!("{:?}", connector.connect(&run).unwrap());
        assert!(rendered.contains(&format!("{api:?}")), "{rendered}");
        assert!(!rendered.contains(KEY), "{rendered}");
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
