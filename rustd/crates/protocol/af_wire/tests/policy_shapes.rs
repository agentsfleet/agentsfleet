//! Policy shapes as the derived schema and the wire carry them.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_wire::policy::{HttpEgress, NetworkPolicy};

/// The stage fraction is published as what the parser enforces: a fraction of
/// the context window, 0 to 1, so a reader never writes a percentage.
#[cfg(feature = "openapi")]
#[test]
fn test_the_published_stage_chunk_threshold_is_a_unit_fraction() {
    let schema = serde_json::to_value(
        <af_wire::policy::ContextBudget<'_> as utoipa::PartialSchema>::schema(),
    )
    .expect("the derived schema serializes");
    let bound = |name: &str| {
        schema
            .pointer(&format!("/properties/stage_chunk_threshold/{name}"))
            .and_then(serde_json::Value::as_f64)
    };

    assert_eq!(
        (bound("minimum"), bound("maximum")),
        (Some(0.0), Some(1.0)),
        "{schema}"
    );
}

// Value: protects=a policy that names no scope keeps restricted HTTP destinations;
// fails_when=an omitted setting widens access or a misspelled mode is accepted.
#[test]
fn http_destination_scope_defaults_and_round_trips() {
    let payload = serde_json::json!({"allow":[]});
    let encoded = payload.to_string();
    let restricted: NetworkPolicy<'_> = serde_json::from_str(&encoded).expect("bare payload");
    assert_eq!(restricted.http_egress, HttpEgress::Restricted);
    assert!(!restricted.package_manager_domains);
    for mode in [HttpEgress::Restricted, HttpEgress::Public] {
        let payload = serde_json::json!({"allow":[],
            "http_egress":mode,"package_manager_domains":true});
        let encoded = payload.to_string();
        let policy: NetworkPolicy<'_> = serde_json::from_str(&encoded).expect("HTTP policy");
        assert_eq!(policy.http_egress, mode);
        assert!(policy.package_manager_domains);
        assert_eq!(serde_json::to_value(policy).expect("round trip"), payload);
    }
    let invalid = serde_json::json!({"allow":[],"http_egress":"unknown"});
    let encoded = invalid.to_string();
    let error = serde_json::from_str::<NetworkPolicy<'_>>(&encoded).expect_err("unknown mode");
    assert_eq!(error.classify(), serde_json::error::Category::Data);
    assert_eq!(error.line(), 1);
    assert_eq!(
        error.column(),
        encoded.find("unknown").expect("mode") + "unknown".len() + 1
    );
}
