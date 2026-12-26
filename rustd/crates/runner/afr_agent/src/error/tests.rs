#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::error::Error as _;

use af_core::error_code;
use af_providers::Connect as _;
use af_wire::inference::{InferenceApi, ModelInference};
use afr_tools::Catalog;
use afr_tools::catalog::FLEET_STEER;

use super::{Error, Unhosted};

#[test]
fn should_carry_the_catalogs_code_and_tool_when_a_run_is_refused() {
    // The fleet tools run over the runner's verbs, so a catalog hosting no
    // handler has nothing to serve one with; every other tool a run builds.
    let refusal = Catalog::new(Vec::new())
        .select(&[FLEET_STEER.name()])
        .unwrap_err();

    let failure = Error::from(refusal);

    assert_eq!(failure.code(), error_code::AGENTSFLEET_INVALID_CONFIG);
    assert_eq!(failure.unhosted(), Some(Unhosted::Tool(FLEET_STEER.name())));
    assert!(failure.to_string().starts_with("[UZ-AGT-008] "));
    let cause = failure.source().unwrap().to_string();
    assert!(
        cause.contains(FLEET_STEER.name()),
        "the cause is the catalog's refusal: {cause}"
    );
}

#[test]
fn should_name_no_tool_when_a_checkpoint_failed() {
    let failure = Error::checkpoint(af_providers::Error::refused(503));

    assert_eq!(failure.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(failure.unhosted(), None);
}

#[test]
fn should_preserve_a_real_scrub_refusal_without_naming_an_unhosted_resource() {
    // The matcher checks this sparse mapping's length before reading any bytes.
    // Its size refusal needs virtual address space, not a multi-gigabyte allocation.
    let length = aho_corasick::PatternID::MAX
        .as_usize()
        .checked_add(1)
        .unwrap();
    let pattern = memmap2::MmapMut::map_anon(length).unwrap();
    let refusal = aho_corasick::AhoCorasick::new([pattern.as_ref()]).unwrap_err();

    let failure = Error::from(af_secrets::Error::from(refusal));

    assert_eq!(failure.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(failure.unhosted(), None);
    let scrub = failure.source().unwrap();
    assert!(scrub.is::<af_secrets::Error>());
    assert!(scrub.source().unwrap().is::<aho_corasick::BuildError>());
}

/// The URL of a self-hosted endpoint at a loopback literal, which no runner
/// dials.
const PRIVATE_URL: &str = "https://127.0.0.1/v1";

#[test]
fn should_refuse_a_private_persisted_endpoint_without_mistaking_it_for_an_unhosted_provider() {
    let mut policy = af_egress::fixture::policy();
    policy.context.context_cap_tokens = 128_000;
    policy.inference = Some(ModelInference {
        api: InferenceApi::Chat,
        base_url: PRIVATE_URL.into(),
        dialect: None,
        max_output_tokens: 16_384,
        max_input_tokens: None,
        inputs: af_wire::inference::default_inputs(),
    });
    let connector = af_providers::Connector::new().unwrap();

    let refused = Error::from(connector.admit(&policy).unwrap_err());

    assert_eq!(refused.code(), error_code::AGENTSFLEET_INVALID_CONFIG);
    assert_eq!(
        refused.unhosted(),
        None,
        "the configured provider has a wire; its endpoint is invalid"
    );
    assert!(
        refused
            .source()
            .unwrap()
            .to_string()
            .contains("inference settings")
    );
}

/// A guest agent failure under the scripted engine is the engine's own fault:
/// logged as an internal failure, and naming nothing the run asked for.
#[cfg(feature = "test-util")]
#[test]
fn should_log_an_agent_failure_as_internal_and_name_nothing_unhosted() {
    let lost = af_guest_wire::Error::from(std::io::Error::other("the guest agent socket closed"));

    let failure = Error::from(lost);

    assert_eq!(failure.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(failure.unhosted(), None);
}

#[test]
fn should_keep_the_identity_and_context_codes_and_name_nothing_unhosted() {
    let minted = af_crypto::entropy::Entropy::new()
        .uuid7(jiff::Timestamp::MIN)
        .unwrap_err();
    let minted_code = minted.code();
    let stale = af_context::Error::stale();
    let stale_code = stale.code();

    let identity = Error::from(minted);
    let context = Error::from(stale);

    assert_eq!(identity.code(), minted_code);
    assert_eq!(context.code(), stale_code);
    for failure in [identity, context] {
        assert_eq!(failure.unhosted(), None, "{failure}");
    }
}

#[test]
fn should_name_nothing_unhosted_for_a_recovery_or_durable_task_refusal() {
    let recovery = super::recovery_invalid("assigned recovery has no restore owner");
    let decision = crate::decision::unavailable();

    assert_eq!(recovery.code(), error_code::RUN_CHECKPOINT_INCOMPATIBLE);
    assert_eq!(decision.code(), error_code::INTERNAL_OPERATION_FAILED);
    assert_eq!(recovery.unhosted(), None);
    assert_eq!(decision.unhosted(), None);
}
