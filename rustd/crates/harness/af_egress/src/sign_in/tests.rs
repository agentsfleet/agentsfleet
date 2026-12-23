use serde_json::json;

use super::{HostSignIn, Lookup};
use crate::fixture::{ELASTIC, GITHUB, GRAFANA, policy};

#[test]
fn should_resolve_mintable_and_static_sign_ins_by_canonical_host() {
    let policy = policy();
    let lookup = Lookup::from_policy(&policy);

    assert!(matches!(
        lookup.held(GITHUB).first(),
        Some(HostSignIn::Mintable { name: "github", .. })
    ));
    assert!(matches!(
        lookup.held("API.GITHUB.COM.").first(),
        Some(HostSignIn::Mintable { name: "github", .. })
    ));
    assert!(matches!(
        lookup.held("uploads.github.com").first(),
        Some(HostSignIn::Mintable { name: "github", .. })
    ));
    assert!(matches!(
        lookup.held(GRAFANA).first(),
        Some(HostSignIn::Static {
            name: "grafana",
            ..
        })
    ));
    assert!(matches!(
        lookup.held(ELASTIC).first(),
        Some(HostSignIn::Static {
            name: "elastic",
            ..
        })
    ));
    assert!(lookup.held("unclaimed.example").is_empty());
}

#[test]
fn a_connection_and_a_secret_on_one_host_are_both_held() {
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

    let lookup = Lookup::from_policy(&policy);

    let names: Vec<&str> = lookup.held(GITHUB).iter().map(HostSignIn::name).collect();
    assert_eq!(names, ["github", "rogue-github"], "connections first");
    assert!(lookup.held("unclaimed.example").is_empty());
}

#[test]
fn should_detect_case_insensitive_header_conflicts() -> Result<(), Box<dyn std::error::Error>> {
    let policy = policy();
    let lookup = Lookup::from_policy(&policy);

    let github = lookup
        .held(GITHUB)
        .first()
        .ok_or("missing github sign-in")?;
    let auth_header = [("authorization".to_owned(), "Bearer x".to_owned())];
    let accept_header = [("Accept".to_owned(), "application/json".to_owned())];
    assert_eq!(github.conflict_in(&auth_header), Some("authorization"));
    assert_eq!(github.conflict_in(&accept_header), None);

    let elastic = lookup
        .held(ELASTIC)
        .first()
        .ok_or("missing elastic sign-in")?;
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

    assert!(lookup.held("legacy.example").is_empty());
}

#[test]
fn a_run_holds_the_names_its_policy_signs_in_with() {
    let mut policy = policy();
    policy.mintable.push(af_wire::policy::Mintable {
        name: std::borrow::Cow::Borrowed("linear"),
        integration: std::borrow::Cow::Borrowed("linear"),
        allowed_hosts: vec![std::borrow::Cow::Borrowed("api.linear.app")],
    });
    let lookup = Lookup::from_policy(&policy);

    assert!(lookup.holds("grafana"));
    assert!(
        !lookup.holds("linear"),
        "mintable apps check live daemon restrictions on request_access"
    );
    assert!(
        !lookup.holds("github"),
        "mintable apps check live daemon restrictions on request_access"
    );
    assert!(!lookup.holds("GRAFANA"), "vault names are exact");
    assert!(!lookup.holds("sentry"));
}
