#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::path::Path;

use af_core::env::MapEnv;

use super::{Config, DEFAULT_STORAGE_HOME, ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME};

const URL: &str = "https://api.example.test";
const TOKEN: &str = "agt_r_secret";

fn read(pairs: &[(&str, &str)]) -> crate::Result<Config> {
    Config::from_env(&MapEnv::from_pairs(
        std::iter::once((super::ENV_STREAM_URL, "https://runner.example.test:4443"))
            .chain(pairs.iter().copied()),
    ))
}

#[test]
fn the_native_stream_origin_is_required_independently_of_the_http_api() {
    let env = MapEnv::from_pairs([(ENV_API_URL, URL), (ENV_RUNNER_TOKEN, TOKEN)]);
    let refusal = Config::from_env(&env).unwrap_err();
    assert!(refusal.to_string().contains(super::ENV_STREAM_URL));
}

#[test]
fn a_complete_environment_reads_with_the_default_home() {
    let config = read(&[(ENV_API_URL, URL), (ENV_RUNNER_TOKEN, TOKEN)]).unwrap();

    assert_eq!(config.api_url().as_str(), "https://api.example.test/");
    assert_eq!(config.token().expose(), TOKEN);
    assert_eq!(config.storage_home(), Path::new(DEFAULT_STORAGE_HOME));
}

#[test]
fn a_path_prefix_survives_as_a_directory_routes_join_under() {
    let config = read(&[
        (ENV_API_URL, "https://h.test/api"),
        (ENV_RUNNER_TOKEN, TOKEN),
    ])
    .unwrap();
    let joined = config.api_url().join("v1/runners/me/runs").unwrap();

    assert_eq!(joined.as_str(), "https://h.test/api/v1/runners/me/runs");
}

#[test]
fn a_set_storage_home_wins() {
    let config = read(&[
        (ENV_API_URL, URL),
        (ENV_RUNNER_TOKEN, TOKEN),
        (ENV_STORAGE_HOME, "/srv/r"),
    ])
    .unwrap();

    assert_eq!(config.storage_home(), Path::new("/srv/r"));
}

#[test]
fn the_token_never_prints() {
    let config = read(&[(ENV_API_URL, URL), (ENV_RUNNER_TOKEN, TOKEN)]).unwrap();

    assert!(!format!("{config:?}").contains("secret"));
}

#[test]
fn each_missing_or_malformed_setting_refuses_by_name() {
    let cases = [
        (
            vec![(ENV_RUNNER_TOKEN, TOKEN)],
            "AGENTSFLEET_API_URL is not set",
        ),
        (
            vec![(ENV_API_URL, "  "), (ENV_RUNNER_TOKEN, TOKEN)],
            "AGENTSFLEET_API_URL is not set",
        ),
        (
            vec![(ENV_API_URL, "ftp://x"), (ENV_RUNNER_TOKEN, TOKEN)],
            "not an http or https address",
        ),
        (
            vec![(ENV_API_URL, "not a url"), (ENV_RUNNER_TOKEN, TOKEN)],
            "address is not usable",
        ),
        (
            vec![(ENV_API_URL, URL)],
            "AGENTSFLEET_RUNNER_TOKEN is not set",
        ),
        (
            vec![(ENV_API_URL, URL), (ENV_RUNNER_TOKEN, "agt_t_tenant")],
            "not an agt_r runner token",
        ),
    ];

    for (pairs, expected) in cases {
        let refusal = read(&pairs).unwrap_err().to_string();
        assert!(refusal.contains(expected), "{refusal}");
    }
}

#[test]
fn a_stream_origin_that_is_not_bare_https_refuses_by_name() {
    for origin in [
        "http://runner.example.test:4443",
        "https://runner.example.test:4443/path",
    ] {
        let refusal = Config::from_env(&MapEnv::from_pairs([
            (ENV_API_URL, URL),
            (ENV_RUNNER_TOKEN, TOKEN),
            (super::ENV_STREAM_URL, origin),
        ]))
        .unwrap_err();
        assert!(
            matches!(
                refusal.kind(),
                crate::error::ErrorKind::Boundary { detail, .. }
                    if detail.starts_with("AGENTSFLEET_RUNNER_STREAM_URL must be an HTTPS origin")
            ),
            "{origin}: {refusal}"
        );
    }
}

#[test]
fn the_default_runtime_policy_is_the_existing_runner_behavior() {
    assert_eq!(
        super::RuntimePolicy::default(),
        super::RuntimePolicy::DEFAULT
    );
}

#[test]
fn stream_config_applies_max_udp_payload_override() -> crate::Result<()> {
    let env = MapEnv::from_pairs([(super::ENV_STREAM_URL, "https://runner.example.test:4443")]);
    let config = super::stream::StreamConfig::from_env(&env)?.with_max_udp_payload(1280);
    assert_eq!(
        config.trust,
        af_stream::tls::Trust::default().with_receive_limit(1280)
    );
    assert_ne!(config.trust, af_stream::tls::Trust::default());
    Ok(())
}
