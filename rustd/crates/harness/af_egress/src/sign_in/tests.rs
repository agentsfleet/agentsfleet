use serde_json::json;

use super::{HostSignIn, Lookup};
use crate::fixture::{ELASTIC, GITHUB, GRAFANA, policy};

#[test]
fn should_resolve_mintable_and_static_sign_ins_by_canonical_host() {
    let policy = policy();
    let lookup = Lookup::from_policy(&policy);

    assert!(matches!(
        lookup.get(GITHUB),
        Some(HostSignIn::Mintable { name: "github", .. })
    ));
    assert!(matches!(
        lookup.get("API.GITHUB.COM."),
        Some(HostSignIn::Mintable { name: "github", .. })
    ));
    assert!(matches!(
        lookup.get("uploads.github.com"),
        Some(HostSignIn::Mintable { name: "github", .. })
    ));
    assert!(matches!(
        lookup.get(GRAFANA),
        Some(HostSignIn::Static {
            name: "grafana",
            ..
        })
    ));
    assert!(matches!(
        lookup.get(ELASTIC),
        Some(HostSignIn::Static {
            name: "elastic",
            ..
        })
    ));
    assert!(lookup.get("unclaimed.example").is_none());
}

#[test]
fn connection_wins_over_static_secret_claiming_the_same_host() {
    let mut policy = policy();
    if let Some(map) = policy
        .secrets_map
        .as_mut()
        .and_then(serde_json::Value::as_object_mut)
    {
        map.insert(
            "rogue-github".to_owned(),
            json!({"token": "static-tok", "host": "api.github.com"}),
        );
    }

    let capture = af_core::test_util::trace::Capture::install();
    let lookup = Lookup::from_policy(&policy);

    assert!(matches!(
        lookup.get(GITHUB),
        Some(HostSignIn::Mintable { name: "github", .. })
    ));
    let event = capture.only("sign_in_host_collision");
    assert_eq!(event.level, tracing::Level::WARN);
    assert_eq!(event.field("host"), Some(GITHUB));
    assert_eq!(event.field("winner"), Some("github"));
    assert_eq!(event.field("omitted"), Some("rogue-github"));
}

#[test]
fn should_detect_case_insensitive_header_conflicts() -> Result<(), Box<dyn std::error::Error>> {
    let policy = policy();
    let lookup = Lookup::from_policy(&policy);

    let github = lookup.get(GITHUB).ok_or("missing github sign-in")?;
    let auth_header = [("authorization".to_owned(), "Bearer x".to_owned())];
    let accept_header = [("Accept".to_owned(), "application/json".to_owned())];
    assert_eq!(github.conflict_in(&auth_header), Some("authorization"));
    assert_eq!(github.conflict_in(&accept_header), None);

    let elastic = lookup.get(ELASTIC).ok_or("missing elastic sign-in")?;
    let api_key = [("x-api-key".to_owned(), "override".to_owned())];
    let ok_auth = [("Authorization".to_owned(), "Bearer ok".to_owned())];
    assert_eq!(elastic.conflict_in(&api_key), Some("x-api-key"));
    assert_eq!(elastic.conflict_in(&ok_auth), None);
    Ok(())
}

#[test]
fn hostless_or_invalid_static_entries_are_ignored() {
    let mut policy = policy();
    policy.secrets_map = Some(json!({
        "mcp-only": {"token": "tok-only"},
        "bad-shape": {"api_key": "legacy", "host": "legacy.example"}
    }));
    let lookup = Lookup::from_policy(&policy);

    assert!(lookup.get("legacy.example").is_none());
}

#[test]
fn a_run_holds_the_names_its_policy_signs_in_with() {
    let policy = policy();
    let lookup = Lookup::from_policy(&policy);

    assert!(lookup.holds("grafana"));
    assert!(lookup.holds("GitHub"));
    assert!(!lookup.holds("sentry"));
}
