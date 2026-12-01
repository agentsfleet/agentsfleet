#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use super::{Access, Reach, RepositoryBinding, RepositoryPublication};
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

    assert_eq!(binding.reach(), &Reach::Read);
    assert_eq!(binding.access(), Access::Read);
    assert_eq!(binding.publication(), RepositoryPublication::EventDraft);
}

#[test]
fn a_write_scope_carries_its_base_and_reads_back_from_its_record() {
    let binding =
        RepositoryBinding::parse(r#"{"repositories": ["a/b"], "access": "write", "base": "dev"}"#)
            .expect("a write scope with a base is complete");

    assert_eq!(binding.reach(), &Reach::Write { base: "dev".into() });
    let recorded = serde_json::to_string(&binding.recorded()).expect("a record serializes");
    assert_eq!(
        recorded,
        r#"{"repositories":["a/b"],"access":"write","base":"dev"}"#
    );
    let again = RepositoryBinding::parse(&recorded).expect("a stored scope reads back");
    assert_eq!(again, binding);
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
fn a_read_scope_that_names_a_base_is_refused() {
    assert!(matches!(
        refused(r#"{"repositories": ["a/b"], "access": "read", "base": "main"}"#).kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));
}

#[test]
fn a_write_scope_without_a_base_is_refused() {
    assert!(matches!(
        refused(r#"{"repositories": ["a/b"], "access": "write"}"#).kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));
}

#[test]
fn an_unknown_key_is_refused_by_its_path() {
    let failure =
        refused(r#"{"repositories": ["a/b"], "access": "read", "repository_base": "main"}"#);
    assert!(
        matches!(failure.kind(), ErrorKind::UnsupportedKey { path } if &**path == "repository_base"),
        "{failure:?}"
    );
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
fn existing_pr_publication_needs_write_and_a_base() {
    let read = r#"{"repositories": ["a/b"], "access": "read", "publication": "existing_pr"}"#;
    assert!(matches!(
        refused(read).kind(),
        ErrorKind::InvalidRepositoryBinding { .. }
    ));

    let write = r#"{"repositories": ["acme/widgets"], "access": "write", "base": "main", "publication": "existing_pr"}"#;
    let binding = RepositoryBinding::parse(write).expect("write and a base are the whole scope");
    assert_eq!(binding.publication(), RepositoryPublication::ExistingPr);
    let recorded = serde_json::to_string(&binding.recorded()).expect("a record serializes");
    assert_eq!(
        recorded,
        r#"{"repositories":["acme/widgets"],"access":"write","base":"main","publication":"existing_pr"}"#
    );
    assert_eq!(
        RepositoryBinding::parse(&recorded).expect("a stored scope reads back"),
        binding
    );
}

#[test]
fn a_scope_naming_validation_workflows_is_refused() {
    let failure = refused(
        r#"{"repositories": ["a/b"], "access": "write", "base": "main", "publication": "existing_pr", "validation_workflows": [{"path": ".github/workflows/ci.yml", "sha256": "0000000000000000000000000000000000000000000000000000000000000000"}]}"#,
    );
    assert!(
        matches!(failure.kind(), ErrorKind::UnsupportedKey { path } if &**path == "validation_workflows"),
        "{failure:?}"
    );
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
    assert_eq!(narrowed.reach(), &Reach::Read);
    assert!(binding.read_repository("org/missing").is_none());
    assert_eq!(binding.read_only().reach(), &Reach::Read);
}

/// A request the workspace's connection authorizes widens what a fleet holds
/// and never narrows it: a write without publication keeps the held
/// existing-PR publication, and a read keeps the held write.
#[test]
fn a_widened_binding_adds_repositories_and_never_drops_write_or_publication() {
    let held = RepositoryBinding::parse(
        r#"{"repositories":["agentsfleet/linkwarden"],"access":"write","base":"dev","publication":"existing_pr"}"#,
    )
    .expect("the scope parses");
    let narrower = RepositoryBinding::parse(
        r#"{"repositories":["agentsfleet/linkwarden"],"access":"write","base":"dev"}"#,
    )
    .expect("the scope parses");
    assert_eq!(
        held.widened(&narrower),
        held,
        "a write without publication drops nothing"
    );

    let read_elsewhere =
        RepositoryBinding::parse(r#"{"repositories":["agentsfleet/docs"],"access":"read"}"#)
            .expect("the scope parses");
    let widened = held.widened(&read_elsewhere);
    assert_eq!(
        widened.repositories(),
        ["agentsfleet/linkwarden".into(), "agentsfleet/docs".into()]
    );
    assert_eq!(widened.reach().base(), Some("dev"));
    assert_eq!(widened.publication(), RepositoryPublication::ExistingPr);

    let read = RepositoryBinding::parse(r#"{"repositories":["agentsfleet/docs"],"access":"read"}"#)
        .expect("the scope parses");
    let write_main = RepositoryBinding::parse(
        r#"{"repositories":["Agentsfleet/Docs"],"access":"write","base":"main"}"#,
    )
    .expect("the scope parses");
    let both = read.widened(&write_main);
    assert_eq!(
        both.repositories().len(),
        1,
        "repository names compare case-insensitively"
    );
    assert_eq!(both.reach().base(), Some("main"));
    assert_eq!(both.publication(), RepositoryPublication::EventDraft);
}

/// The firewall bounds an event draft's write to one repository, so a write
/// over several is deliverable only as existing-PR publication; a read over
/// several always is.
#[test]
fn only_a_single_repository_event_draft_write_is_enforceable() {
    let parse = |scope: &str| RepositoryBinding::parse(scope).expect("the scope parses");
    assert!(parse(r#"{"repositories":["a/one"],"access":"write","base":"main"}"#).enforceable());
    assert!(
        !parse(r#"{"repositories":["a/one","a/two"],"access":"write","base":"main"}"#)
            .enforceable()
    );
    assert!(
        parse(r#"{"repositories":["a/one","a/two"],"access":"write","base":"main","publication":"existing_pr"}"#)
            .enforceable()
    );
    assert!(parse(r#"{"repositories":["a/one","a/two"],"access":"read"}"#).enforceable());
}
