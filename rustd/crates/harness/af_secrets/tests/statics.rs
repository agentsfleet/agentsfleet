use serde_json::json;

use af_secrets::StaticSecrets;

#[test]
fn test_static_secrets_read_fields_and_host() {
    let map = json!({"github": {"token": "ghp_1", "host": "api.github.com", "n": 7}});
    let secrets = StaticSecrets::new(Some(&map));

    assert_eq!(secrets.field("github", "token"), Some("ghp_1"));
    assert_eq!(secrets.host("github"), Some("api.github.com"));
    assert_eq!(
        secrets.field("github", "n"),
        None,
        "a number is no string field"
    );
    assert_eq!(secrets.field("slack", "token"), None);
    assert!(secrets.contains("github"));
    assert!(!secrets.contains("slack"));
}

/// A refusal may name a credential's fields: the names come back, never a
/// value, and only string fields count, as `field` reads them.
#[test]
fn test_field_names_name_string_fields_and_no_values() {
    let map = json!({"github": {"token": "ghp_1", "host": "api.github.com", "n": 7}});
    let secrets = StaticSecrets::new(Some(&map));

    let mut names = secrets.field_names("github").unwrap_or_default();
    names.sort_unstable();

    assert_eq!(names, vec!["host", "token"]);
    assert_eq!(secrets.field_names("slack"), None);
}

#[test]
fn test_static_secret_values_skip_the_host_and_non_strings() {
    let map = json!({
        "github": {"token": "ghp_1", "host": "api.github.com"},
        "fly": {"api_token": "fly_1", "ttl": 30},
        "broken": "not an object"
    });

    let mut values: Vec<_> = StaticSecrets::new(Some(&map))
        .values()
        .map(|(k, v)| (k, v.as_str().to_owned()))
        .collect();
    values.sort();

    assert_eq!(
        values,
        vec![
            ("fly.api_token".to_owned(), "fly_1".to_owned()),
            ("github.token".to_owned(), "ghp_1".to_owned()),
        ]
    );
}

#[test]
fn test_static_secret_values_include_headers_and_derived_basic() {
    let map = json!({
        "metrics": {"username": "alice", "password": "secret", "host": "metrics.example.com"},
        "billing": {"headers": {"X-API-Key": "k-live-99"}, "host": "billing.example.com"}
    });
    let mut values: Vec<_> = StaticSecrets::new(Some(&map))
        .values()
        .map(|(k, v)| (k, v.as_str().to_owned()))
        .collect();
    values.sort();

    assert_eq!(
        values,
        vec![
            (
                "billing.headers.x-api-key".to_owned(),
                "k-live-99".to_owned()
            ),
            ("metrics.basic".to_owned(), "YWxpY2U6c2VjcmV0".to_owned()),
            ("metrics.password".to_owned(), "secret".to_owned()),
            ("metrics.username".to_owned(), "alice".to_owned()),
        ]
    );
}

#[test]
fn test_static_secrets_tolerate_an_absent_or_odd_map() {
    for map in [None, Some(json!([1, 2])), Some(json!("x"))] {
        let secrets = StaticSecrets::new(map.as_ref());
        assert_eq!(secrets.values().count(), 0);
        assert!(!secrets.contains("github"));
    }
}

/// A map read without a `Value` around it yields what the policy view does,
/// so the daemon and the runner mask the same names.
#[test]
fn test_a_map_view_reads_as_the_policy_view() {
    let policy = json!({"github": {"token": "ghp_1", "host": "api.github.com"}});
    let map = policy.as_object().cloned().unwrap_or_default();

    let from_map: Vec<_> = StaticSecrets::of_map(&map)
        .values()
        .map(|(k, v)| (k, v.as_str().to_owned()))
        .collect();
    let from_policy: Vec<_> = StaticSecrets::new(Some(&policy))
        .values()
        .map(|(k, v)| (k, v.as_str().to_owned()))
        .collect();

    assert_eq!(from_map, from_policy);
    assert_eq!(
        from_map,
        vec![("github.token".to_owned(), "ghp_1".to_owned())]
    );
}
