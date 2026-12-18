//! Which approved GitHub scope covers a request, and which secret hosts a
//! request may name, decided without a datastore.
#![expect(
    clippy::expect_used,
    reason = "a refused fixture fails the proof loudly"
)]

use af_fleet_runtime::config::RepositoryBinding;
use serde_json::json;

use super::readable_host;

fn scope(value: &serde_json::Value) -> RepositoryBinding {
    RepositoryBinding::parse(&value.to_string()).expect("a scope the parser reads")
}

fn read(repositories: &[&str]) -> RepositoryBinding {
    scope(&json!({"repositories": repositories, "access": "read"}))
}

fn write(repositories: &[&str], base: Option<&str>) -> RepositoryBinding {
    let value = base.map_or_else(
        || json!({"repositories": repositories, "access": "write"}),
        |base| json!({"repositories": repositories, "access": "write", "base": base}),
    );
    scope(&value)
}

#[test]
fn an_approved_scope_covers_a_request_inside_it() {
    let held = write(&["org/app", "org/lib"], Some("main"));

    assert!(held.covers(&read(&["org/app"])));
    assert!(
        held.covers(&read(&["ORG/App"])),
        "repositories match without case"
    );
    assert!(held.covers(&write(&["org/lib"], Some("main"))));
    assert!(held.covers(&write(&["org/lib"], None)));
    assert!(read(&["org/app"]).covers(&read(&["org/app"])));
}

#[test]
fn a_wider_request_is_not_covered() {
    let held = read(&["org/app"]);

    assert!(
        !held.covers(&write(&["org/app"], Some("main"))),
        "write past read"
    );
    assert!(
        !held.covers(&read(&["org/app", "org/other"])),
        "another repository"
    );
    assert!(
        !write(&["org/app"], Some("main")).covers(&write(&["org/app"], Some("release"))),
        "another base"
    );
}

#[test]
fn a_secret_host_must_name_a_reachable_host() {
    for (stored, expected) in [
        (
            json!({"token": "t", "host": "api.sentry.io"}),
            "api.sentry.io",
        ),
        (
            json!({"token": "t", "host": "https://API.Sentry.io:443/api"}),
            "api.sentry.io",
        ),
    ] {
        assert_eq!(
            readable_host(&stored).ok().as_deref(),
            Some(expected),
            "{stored}"
        );
    }
    for stored in [
        json!({"token": "t", "host": 443}),
        json!({"token": "t", "host": "https://"}),
        json!({"token": "t", "host": ""}),
    ] {
        let refused = readable_host(&stored).expect_err("no host a request reaches");
        assert_eq!(
            refused.code(),
            af_core::error_code::INVALID_REQUEST,
            "{stored}"
        );
    }
}

#[test]
fn should_refuse_access_to_secret_without_host() {
    let refused =
        readable_host(&json!({"token": "t"})).expect_err("a host-less secret cannot be asked for");
    assert_eq!(refused.code(), af_core::error_code::INVALID_REQUEST);
    assert!(
        refused.detail().contains("agentsfleet secrets update"),
        "{}",
        refused.detail()
    );
}

#[test]
fn a_scope_is_taken_only_where_the_row_says_so() {
    use afd_credential::secrets::{Connector as _, Connectors as _, Exchange, Registry, Scope};

    assert_eq!(
        Registry::SHIPPED.resolve("github").map(|c| c.scope()),
        Some(Scope::Repositories)
    );
    assert_eq!(
        Registry::SHIPPED.resolve("linear").map(|c| c.scope()),
        Some(Scope::None)
    );

    #[derive(Debug)]
    struct CustomScoped;
    impl afd_credential::secrets::Connector for CustomScoped {
        fn name(&self) -> &str {
            "forge"
        }
        fn exchange(&self) -> Exchange {
            Exchange::GithubApp
        }
        fn allowed_hosts(&self) -> &[&'static str] {
            &["api.forge.example"]
        }
        fn scope(&self) -> Scope {
            Scope::Repositories
        }
    }
    assert_eq!(CustomScoped.scope(), Scope::Repositories);
}
