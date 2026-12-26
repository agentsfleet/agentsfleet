//! Each enrolment bound at its edge, answered with its own sentence.

#![expect(
    clippy::expect_used,
    reason = "validated boundary values are test fixture preconditions"
)]

use af_wire::runner::{HOST_ID_MAX_BYTES, NetworkPolicy, SandboxTier};

use super::*;

fn policy(registry_allowlist: Vec<Cow<'_, str>>, worker_count: u32) -> AssignedPolicy<'_> {
    AssignedPolicy {
        durable_tasks_enabled: af_wire::test_util::DURABLE_TASKS_DEFAULT_ENABLED,
        decision_model_id: None,
        sandbox_tier: SandboxTier::Firecracker,
        network_policy: NetworkPolicy::AllowListEgress,
        registry_allowlist,
        worker_count,
    }
}

fn request(host_id: String, assigned_policy: AssignedPolicy<'static>) -> RegisterRequest<'static> {
    RegisterRequest {
        host_id: Cow::Owned(host_id),
        assigned_policy,
        labels: Vec::new(),
    }
}

/// The sentence a request earns, or `None` when it is accepted.
fn refused(value: &RegisterRequest<'_>) -> Option<&'static str> {
    registration(value).err().map(|error| error.detail())
}

#[test]
fn decision_model_identity_is_canonical_bounded_and_preserves_the_parser_cause() {
    use std::error::Error as _;
    let mut selected = policy(Vec::new(), 2);
    let id = "0199f0c0-0000-7000-8000-000000000001";
    selected.decision_model_id = Some(Cow::Borrowed(id));
    let accepted = assignment(&selected).expect("canonical model selection");
    assert_eq!(
        accepted.decision_model_id.as_ref().map(Uuid7::as_str),
        Some(id)
    );
    assert_eq!(accepted.worker_count.get(), 2);
    for malformed in [
        "",
        "not-a-model",
        "0199F0C0-0000-7000-8000-000000000001",
        "0199f0c0-0000-4000-8000-000000000001",
    ] {
        selected.decision_model_id = Some(Cow::Borrowed(malformed));
        let refused = assignment(&selected).expect_err("invalid operator input");
        assert_eq!(refused.code(), af_core::error_code::INVALID_REQUEST);
        assert_eq!(refused.detail(), DETAIL_DECISION_MODEL_ID);
        assert!(refused.is_rejected());
        assert!(!refused.to_string().contains(malformed) || malformed.is_empty());
        if malformed.len() == 36 {
            assert!(refused.source().is_some(), "semantic parse cause survives");
        }
    }
    selected.decision_model_id = None;
    assert!(
        assignment(&selected)
            .expect("clear selection")
            .decision_model_id
            .is_none()
    );
}

#[test]
fn test_register_request_bounds_refuse_with_their_sentences() {
    let host = || "runner.example".to_owned();
    assert_eq!(refused(&request(host(), policy(Vec::new(), 1))), None);

    let long_host = "h".repeat(HOST_ID_MAX_BYTES + 1);
    assert_eq!(
        refused(&request(long_host, policy(Vec::new(), 1))),
        Some(DETAIL_HOST_ID_BOUNDS)
    );

    let six_digit_port = vec![Cow::Borrowed("registry.example:123456")];
    assert_eq!(
        refused(&request(host(), policy(six_digit_port, 1))),
        Some(DETAIL_REGISTRY_ALLOWLIST)
    );

    let labelled = |labels: Vec<Cow<'static, str>>| RegisterRequest {
        labels,
        ..request(host(), policy(Vec::new(), 1))
    };
    assert_eq!(
        refused(&labelled(vec![Cow::Owned("l".repeat(TEXT_MAX_CHARS + 1))])),
        Some(DETAIL_LABELS)
    );
}

#[test]
fn the_label_sentence_names_its_own_bound() {
    assert!(DETAIL_LABELS.contains(&TEXT_MAX_CHARS.to_string()));
}

#[test]
fn worker_counts_are_clamped_at_the_boundary() {
    assert_eq!(
        assignment(&policy(Vec::new(), 0))
            .expect("zero workers is clamped")
            .worker_count
            .get(),
        1
    );
    assert_eq!(
        registration(&request("h".to_owned(), policy(Vec::new(), u32::MAX)))
            .expect("an excessive worker count is clamped")
            .assignment
            .worker_count
            .get(),
        2_147_483_647
    );
    assert_eq!(
        assignment(&policy(Vec::new(), 65))
            .expect("any count of workers is kept")
            .worker_count
            .get(),
        65
    );
}

#[test]
fn registry_entries_accept_only_bare_hosts_and_optional_decimal_ports() {
    for admitted in ["registry.example", "registry_1.example:443"] {
        let _stored = assignment(&policy(vec![Cow::Borrowed(admitted)], 1))
            .expect("a bare registry host is accepted");
    }
    for refused in [
        "",
        ":443",
        "registry.example:",
        "registry.example:123456",
        "registry.example:44x",
        "registry.example:443:extra",
        "https://registry.example",
        "bad host",
    ] {
        let error = assignment(&policy(vec![Cow::Borrowed(refused)], 1))
            .expect_err("the registry entry is not a host[:port]");
        assert_eq!(error.detail(), DETAIL_REGISTRY_ALLOWLIST, "{refused}");
    }
}
