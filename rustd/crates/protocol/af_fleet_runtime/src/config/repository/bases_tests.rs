//! `bases` as a scope names it: the bounds on each entry's repository and
//! branch, and the one repository two entries may not share.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use std::collections::BTreeSet;

use super::{REASON_REPEATED_BASE, RepositoryBinding};
use crate::error::ErrorKind;

/// A write scope listing `listed` whose `bases` names `key` on `branch`.
fn scope(listed: &str, key: &str, branch: &str) -> String {
    format!(
        r#"{{"repositories": ["{listed}"], "access": "write", "bases": {{"{key}": "{branch}"}}}}"#
    )
}

/// The distinct paths a refused scope's bounds report names, or `None` when the
/// scope was refused for anything other than a bound.
fn out_of_bounds_at(scope: &str) -> Option<BTreeSet<String>> {
    match RepositoryBinding::parse(scope)
        .expect_err("the scope is refused")
        .kind()
    {
        ErrorKind::OutOfBounds { source } => {
            Some(source.iter().map(|(path, _)| path.to_string()).collect())
        }
        _ => None,
    }
}

/// The one path a refusal is expected at.
fn at(path: &str) -> BTreeSet<String> {
    BTreeSet::from([path.to_owned()])
}

#[test]
fn a_bases_key_that_is_empty_oversized_or_not_owner_and_name_is_refused_at_its_entry() {
    let oversized = format!("a/{}", "b".repeat(254));
    for key in [
        "",
        oversized.as_str(),
        "a",
        "a/",
        "/b",
        "a/b/c",
        "a /b",
        "ünï/cødé x",
    ] {
        assert_eq!(
            out_of_bounds_at(&scope("a/b", key, "main")),
            Some(at("bases[0].repository")),
            "{key:?}"
        );
    }
}

#[test]
fn a_bases_entry_holds_255_characters_on_each_side_and_refuses_256() {
    let repository = format!("a/{}", "b".repeat(253));
    let branch = "ä".repeat(255);
    let binding = RepositoryBinding::parse(&scope(&repository, &repository, &branch))
        .expect("255 characters on each side are within bounds");
    assert_eq!(binding.base_for(&repository), Some(branch.as_str()));

    let oversized_branch = "ä".repeat(256);
    assert_eq!(
        out_of_bounds_at(&scope("a/b", "a/b", &oversized_branch)),
        Some(at("bases[0].branch"))
    );
}

#[test]
fn a_bases_branch_may_not_reach_outside_itself() {
    for branch in ["main", "release/2.0"] {
        let binding = RepositoryBinding::parse(&scope("a/b", "a/b", branch))
            .expect("a plain branch, or one under a folder");
        assert_eq!(binding.base_for("A/B"), Some(branch));
    }
    for branch in [
        "../etc",
        "main@{1}",
        "main.lock",
        "main~1",
        "/main",
        "main/",
        "",
    ] {
        assert_eq!(
            out_of_bounds_at(&scope("a/b", "a/b", branch)),
            Some(at("bases[0].branch")),
            "{branch:?}"
        );
    }
}

#[test]
fn a_refused_bases_entry_is_named_by_its_position_in_key_order() {
    assert_eq!(
        out_of_bounds_at(
            r#"{"repositories": ["a/b", "a/c"], "access": "write", "bases": {"a/c": "../etc", "a/b": "main"}}"#
        ),
        Some(at("bases[1].branch"))
    );
}

#[test]
fn two_bases_keys_naming_one_repository_in_different_case_are_refused() {
    let failure = RepositoryBinding::parse(
        r#"{"repositories": ["acme/a"], "access": "write", "bases": {"acme/a": "x", "ACME/A": "y"}}"#,
    )
    .expect_err("two entries name `acme/a`");
    assert!(
        matches!(
            failure.kind(),
            ErrorKind::InvalidRepositoryBinding { reason } if *reason == REASON_REPEATED_BASE
        ),
        "{failure:?}"
    );

    let distinct = RepositoryBinding::parse(
        r#"{"repositories": ["acme/a", "acme/b"], "access": "write", "bases": {"acme/a": "x", "ACME/B": "y"}}"#,
    )
    .expect("two entries naming two repositories");
    assert_eq!(distinct.base_for("acme/a"), Some("x"));
    assert_eq!(distinct.base_for("acme/b"), Some("y"));
}
