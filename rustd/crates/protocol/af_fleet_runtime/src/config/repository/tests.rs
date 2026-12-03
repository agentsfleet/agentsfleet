#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use super::{Access, REASON_REPEATED_REPOSITORY, RepositoryBinding};
use crate::error::ErrorKind;

/// A refused scope's error, so each refusal's kind is told apart.
fn refused(scope: &str) -> crate::Error {
    RepositoryBinding::parse(scope).expect_err("the scope is refused")
}

#[test]
fn a_read_scope_takes_no_base() {
    let binding = RepositoryBinding::parse(
        r#"{"repositories": ["agentsfleet/agentsfleet"], "access": "read"}"#,
    )
    .expect("a read scope is complete without a base");

    assert_eq!(binding.access(), Access::Read);
    assert_eq!(binding.base_for("agentsfleet/agentsfleet"), None);
}

#[test]
fn a_write_scope_works_with_or_without_a_base_and_round_trips() {
    let plain = RepositoryBinding::parse(r#"{"repositories": ["a/b"], "access": "write"}"#)
        .expect("a write scope without a base is complete");
    assert_eq!(plain.access(), Access::Write);
    assert_eq!(plain.base_for("a/b"), None);
    let plain_recorded = serde_json::to_string(&plain.recorded()).expect("serializes");
    assert_eq!(
        plain_recorded,
        r#"{"repositories":["a/b"],"access":"write"}"#
    );
    assert_eq!(
        RepositoryBinding::parse(&plain_recorded).expect("round-trips"),
        plain
    );

    let named =
        RepositoryBinding::parse(r#"{"repositories": ["a/b"], "access": "write", "base": "dev"}"#)
            .expect("a write scope with a base is complete");
    assert_eq!(named.base_for("a/b"), Some("dev"));
    assert_eq!(named.base_for("A/B"), Some("dev"));
    let recorded = serde_json::to_string(&named.recorded()).expect("serializes");
    assert_eq!(
        recorded,
        r#"{"repositories":["a/b"],"access":"write","base":"dev"}"#
    );
    assert_eq!(
        RepositoryBinding::parse(&recorded).expect("round-trips"),
        named
    );
}

#[test]
fn a_list_without_an_access_level_is_refused() {
    assert!(matches!(
        refused(r#"{"repositories": ["a/b"]}"#).kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));
}

#[test]
fn an_access_level_without_a_list_is_refused() {
    assert!(matches!(
        refused(r#"{"access": "read"}"#).kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));
}

#[test]
fn an_empty_scope_is_refused() {
    assert!(matches!(
        refused("{}").kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));
}

#[test]
fn an_empty_list_is_refused_because_a_token_scoped_to_nothing_cannot_mint() {
    assert!(matches!(
        refused(r#"{"repositories": [], "access": "read"}"#).kind(),
        ErrorKind::OutOfBounds { .. }
    ));
}

#[test]
fn a_read_scope_that_names_a_base_or_bases_is_refused() {
    assert!(matches!(
        refused(r#"{"repositories": ["a/b"], "access": "read", "base": "main"}"#).kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));
    assert!(matches!(
        refused(r#"{"repositories": ["a/b"], "access": "read", "bases": {"a/b": "main"}}"#).kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));
}

#[test]
fn naming_both_base_and_bases_or_an_unlisted_repository_is_refused() {
    assert!(matches!(
        refused(
            r#"{"repositories": ["a/b"], "access": "write", "base": "main", "bases": {"a/b": "dev"}}"#
        )
        .kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));
    assert!(matches!(
        refused(r#"{"repositories": ["a/b"], "access": "write", "bases": {"a/other": "dev"}}"#)
            .kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));
}

#[test]
fn an_unknown_key_including_retired_publication_is_refused_by_its_path() {
    for (scope, expected) in [
        (
            r#"{"repositories": ["a/b"], "access": "read", "repository_base": "main"}"#,
            "repository_base",
        ),
        (
            r#"{"repositories": ["a/b"], "access": "write", "base": "main", "publication": "existing_pr"}"#,
            "publication",
        ),
    ] {
        let failure = refused(scope);
        assert!(
            matches!(failure.kind(), ErrorKind::UnsupportedKey { path } if &**path == expected),
            "{failure:?}"
        );
    }
}

#[test]
fn an_unknown_access_level_names_the_ones_that_exist() {
    let failure = RepositoryBinding::parse(r#"{"repositories": ["a/b"], "access": "admin"}"#)
        .expect_err("`admin` is not an access level");

    assert!(matches!(failure.kind(), ErrorKind::InvalidFieldType { .. }));
}

#[test]
fn a_repository_that_is_not_owner_and_name_is_refused() {
    for repository in ["a", "a/", "/b", "a/b/c", "a /b", "ünï/cødé x"] {
        let scope = format!(r#"{{"repositories": ["{repository}"], "access": "read"}}"#);
        assert!(
            matches!(refused(&scope).kind(), ErrorKind::OutOfBounds { .. }),
            "{repository}"
        );
    }
}

#[test]
fn a_branch_name_may_not_reach_outside_itself() {
    let binding = |base: &str| {
        RepositoryBinding::parse(&format!(
            r#"{{"repositories": ["a/b"], "access": "write", "base": "{base}"}}"#
        ))
    };

    binding("main").expect("a plain branch");
    binding("release/2.0").expect("a branch under a folder");
    for refused_base in [
        "../etc",
        "main@{1}",
        "main.lock",
        "main~1",
        "/main",
        "main/",
        "",
    ] {
        assert!(binding(refused_base).is_err(), "{refused_base:?}");
    }
}

#[test]
fn a_narrowed_binding_reads_one_repository() {
    let binding = RepositoryBinding::parse(
        r#"{"repositories": ["Org/App", "org/other"], "access": "write", "base": "main"}"#,
    )
    .expect("a write scope");

    let narrowed = binding
        .read_repository("org/app")
        .expect("held, compared without case");
    assert_eq!(narrowed.repositories(), [Box::from("Org/App")]);
    assert_eq!(narrowed.access(), Access::Read);
    assert_eq!(narrowed.base_for("org/app"), None);
    assert!(binding.read_repository("org/missing").is_none());
    assert_eq!(binding.read_only().access(), Access::Read);
    assert!(binding.read_only().bases().is_empty());
}

/// Widening preserves each repository's own base and never drops write access
/// or overwrites another repository's base.
#[test]
fn a_widened_binding_keeps_per_repository_bases_and_never_narrows() {
    let linkwarden = RepositoryBinding::parse(
        r#"{"repositories":["agentsfleet/linkwarden"],"access":"write","base":"dev"}"#,
    )
    .expect("parses");
    let docs_main = RepositoryBinding::parse(
        r#"{"repositories":["agentsfleet/docs"],"access":"write","base":"main"}"#,
    )
    .expect("parses");
    let widened = linkwarden.widened(&docs_main);
    assert_eq!(
        widened.repositories(),
        ["agentsfleet/linkwarden".into(), "agentsfleet/docs".into()]
    );
    assert_eq!(widened.access(), Access::Write);
    assert_eq!(widened.base_for("agentsfleet/linkwarden"), Some("dev"));
    assert_eq!(widened.base_for("agentsfleet/docs"), Some("main"));

    let recorded = serde_json::to_string(&widened.recorded()).expect("serializes");
    assert_eq!(
        recorded,
        r#"{"repositories":["agentsfleet/linkwarden","agentsfleet/docs"],"access":"write","bases":{"agentsfleet/docs":"main","agentsfleet/linkwarden":"dev"}}"#
    );
    assert_eq!(
        RepositoryBinding::parse(&recorded).expect("round-trips"),
        widened
    );

    // Adding a read repo leaves linkwarden on dev and gives docs no base (default branch).
    let read_docs =
        RepositoryBinding::parse(r#"{"repositories":["agentsfleet/docs"],"access":"read"}"#)
            .expect("parses");
    let mixed = linkwarden.widened(&read_docs);
    assert_eq!(mixed.access(), Access::Write);
    assert_eq!(mixed.base_for("agentsfleet/linkwarden"), Some("dev"));
    assert_eq!(mixed.base_for("agentsfleet/docs"), None);

    // Asking for plain write without a base on linkwarden is already covered and drops nothing.
    let plain_write =
        RepositoryBinding::parse(r#"{"repositories":["agentsfleet/linkwarden"],"access":"write"}"#)
            .expect("parses");
    assert!(linkwarden.covers(&plain_write));
    assert_eq!(linkwarden.widened(&plain_write), linkwarden);
    assert!(!plain_write.covers(&linkwarden));

    // Case-insensitive dedup and base upgrade.
    let read_lower =
        RepositoryBinding::parse(r#"{"repositories":["agentsfleet/docs"],"access":"read"}"#)
            .expect("parses");
    let write_upper = RepositoryBinding::parse(
        r#"{"repositories":["Agentsfleet/Docs"],"access":"write","base":"main"}"#,
    )
    .expect("parses");
    let both = read_lower.widened(&write_upper);
    assert_eq!(both.repositories().len(), 1);
    assert_eq!(both.access(), Access::Write);
    assert_eq!(both.base_for("agentsfleet/docs"), Some("main"));
}

#[test]
fn a_base_the_widening_asks_for_replaces_the_held_one_under_the_held_spelling() {
    let held =
        RepositoryBinding::parse(r#"{"repositories":["Org/App"],"access":"write","base":"dev"}"#)
            .expect("parses");
    let asked =
        RepositoryBinding::parse(r#"{"repositories":["org/app"],"access":"write","base":"main"}"#)
            .expect("parses");

    let widened = held.widened(&asked);

    assert_eq!(widened.repositories(), [Box::from("Org/App")]);
    assert_eq!(
        serde_json::to_string(&widened.recorded()).expect("serializes"),
        r#"{"repositories":["Org/App"],"access":"write","base":"main"}"#
    );
}

#[test]
fn a_repository_listed_twice_in_any_case_is_refused() {
    for scope in [
        r#"{"repositories":["acme/a","ACME/A"],"access":"read"}"#,
        r#"{"repositories":["acme/a","acme/a"],"access":"write","base":"x"}"#,
    ] {
        assert!(
            matches!(
                refused(scope).kind(),
                ErrorKind::InvalidRepositoryBinding { reason } if *reason == REASON_REPEATED_REPOSITORY
            ),
            "{scope}"
        );
    }
    RepositoryBinding::parse(r#"{"repositories":["acme/a","acme/b"],"access":"read"}"#)
        .expect("two repositories parse");
}

#[test]
fn a_widened_binding_always_reads_back() {
    let held = RepositoryBinding::parse(
        r#"{"repositories":["Acme/A","acme/b"],"access":"write","base":"x"}"#,
    )
    .expect("parses");
    let asked =
        RepositoryBinding::parse(r#"{"repositories":["acme/a"],"access":"write","base":"y"}"#)
            .expect("parses");

    let widened = held.widened(&asked);
    let recorded = serde_json::to_string(&widened.recorded()).expect("serializes");

    assert_eq!(
        RepositoryBinding::parse(&recorded).expect("reads back"),
        widened
    );
}
