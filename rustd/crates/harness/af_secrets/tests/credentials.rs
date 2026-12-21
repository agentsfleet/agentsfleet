use serde_json::json;

use af_secrets::RunCredentials;

#[test]
fn test_run_credentials_read_fields_and_host() {
    let map = json!({"github": {"token": "ghp_1", "host": "api.github.com", "n": 7}});
    let secrets = RunCredentials::new(Some(&map));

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
    let secrets = RunCredentials::new(Some(&map));

    let mut names = secrets.field_names("github").unwrap_or_default();
    names.sort_unstable();

    assert_eq!(names, vec!["host", "token"]);
    assert_eq!(secrets.field_names("slack"), None);
}

#[test]
fn test_run_credential_values_skip_the_host_and_non_strings() {
    let map = json!({
        "github": {"token": "ghp_1", "host": "api.github.com"},
        "fly": {"api_token": "fly_1", "ttl": 30},
        "broken": "not an object"
    });

    let mut values: Vec<_> = RunCredentials::new(Some(&map))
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
fn test_run_credential_values_include_headers_and_derived_basic() {
    let map = json!({
        "metrics": {"username": "alice", "password": "secret", "host": "metrics.example.com"},
        "billing": {"headers": {"X-API-Key": "k-live-99"}, "host": "billing.example.com"}
    });
    let mut values: Vec<_> = RunCredentials::new(Some(&map))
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
        ]
    );
}

/// Basic-auth usernames are identifiers like `host`, never scrubbed as secrets,
/// so a username that shares a substring with its host (e.g. `postman` on
/// `postman-echo.com`) never corrupts URLs while the password and derived
/// Basic pair stay masked.
#[test]
fn test_basic_username_is_not_scrubbed_while_password_and_basic_pair_stay_masked()
-> af_secrets::Result<()> {
    let map = json!({
        "echo": {
            "username": "postman",
            "password": "s3cr3t-password",
            "host": "postman-echo.com"
        }
    });
    let scrub = af_secrets::Scrub::of_values(RunCredentials::new(Some(&map)).values())?;
    let text = "GET https://postman-echo.com/basic-auth Authorization: Basic cG9zdG1hbjpzM2NyM3QtcGFzc3dvcmQ= raw=s3cr3t-password";
    let masked = scrub.text(text);
    assert!(
        masked.contains("https://postman-echo.com/basic-auth"),
        "URL host must not be corrupted by username: {masked}"
    );
    assert!(
        !masked.contains("cG9zdG1hbjpzM2NyM3QtcGFzc3dvcmQ="),
        "derived basic header must be masked: {masked}"
    );
    assert!(
        !masked.contains("s3cr3t-password"),
        "password must be masked: {masked}"
    );
    Ok(())
}

#[test]
fn test_scheme_prefixed_header_masks_both_full_header_and_bare_credential() -> af_secrets::Result<()>
{
    let map = json!({
        "upstream": {
            "headers": {
                "Authorization": "Bearer tok_scheme_secret_99",
                "X-Proxy-Auth": "Basic dXNlcjpwYXNzOTk="
            },
            "host": "api.example.test"
        }
    });
    let scrub = af_secrets::Scrub::of_values(RunCredentials::new(Some(&map)).values())?;
    let full = scrub.text("Authorization: Bearer tok_scheme_secret_99");
    assert!(
        !full.contains("tok_scheme_secret_99"),
        "full header masked: {full}"
    );
    let bare = scrub.text("upstream echoed bare token tok_scheme_secret_99 and dXNlcjpwYXNzOTk=");
    assert!(
        !bare.contains("tok_scheme_secret_99") && !bare.contains("dXNlcjpwYXNzOTk="),
        "bare credential after Bearer/Basic must also be masked: {bare}"
    );
    Ok(())
}

#[test]
fn test_run_credentials_tolerate_an_absent_or_odd_map() {
    for map in [None, Some(json!([1, 2])), Some(json!("x"))] {
        let secrets = RunCredentials::new(map.as_ref());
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

    let from_map: Vec<_> = RunCredentials::of_map(&map)
        .values()
        .map(|(k, v)| (k, v.as_str().to_owned()))
        .collect();
    let from_policy: Vec<_> = RunCredentials::new(Some(&policy))
        .values()
        .map(|(k, v)| (k, v.as_str().to_owned()))
        .collect();

    assert_eq!(from_map, from_policy);
    assert_eq!(
        from_map,
        vec![("github.token".to_owned(), "ghp_1".to_owned())]
    );
}
