//! How a repository binding becomes run rules, and what those rules cannot reach.

#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]
use super::{API_HOST, CREDENTIAL_GITHUB, DETAIL_NO_REPAIR_BRANCH, build};
use af_fleet_runtime::config::RepositoryBinding;
use af_wire::policy::{HttpMethod, HttpPathMatch, HttpRequestRule};

const BRANCH: &str = "agentsfleet-repair/run-123";

/// The GitHub scope a grant records for the binding under test.
fn scope(repositories: &[&str], access: &str, base: Option<&str>) -> String {
    let base = base.map_or_else(String::new, |base| format!(r#","base":"{base}""#));
    format!(
        r#"{{"repositories":{},"access":"{access}"{base}}}"#,
        serde_json::json!(repositories)
    )
}

fn binding(repositories: &[&str], access: &str, base: Option<&str>) -> RepositoryBinding {
    RepositoryBinding::parse(&scope(repositories, access, base)).expect("the scope parses")
}

/// The rules for a binding, or a panic naming what refused.
fn rules(binding: &RepositoryBinding, branch: Option<&str>) -> Vec<HttpRequestRule<'static>> {
    let origins = build(binding, branch, false).expect("this binding is bounded");
    let [origin] = origins.as_slice() else {
        panic!("one host, one policy; got {}", origins.len())
    };
    assert_eq!(origin.host, API_HOST);
    assert_eq!(origin.credential_names, vec![CREDENTIAL_GITHUB]);
    origin
        .requests
        .iter()
        .map(|rule| HttpRequestRule {
            method: rule.method,
            path: rule.path.to_string().into(),
            path_match: rule.path_match,
            json_fields: rule
                .json_fields
                .iter()
                .map(|field| af_wire::policy::HttpJsonFieldRule {
                    name: field.name.to_string().into(),
                    string_value: field.string_value.as_ref().map(|v| v.to_string().into()),
                    boolean_value: field.boolean_value,
                })
                .collect(),
            permitted_fields: rule.permitted_fields.as_ref().map(|fields| {
                fields
                    .iter()
                    .map(|field| field.to_string().into())
                    .collect()
            }),
        })
        .collect()
}

#[test]
fn a_read_binding_admits_only_reads_of_its_own_repositories() {
    let read = binding(&["acme/widgets", "acme/gadgets"], "read", None);
    let rules = rules(&read, None);

    // Two methods per repository, and nothing else — no POST reaches a
    // read-bound fleet however its model is talked into asking.
    assert_eq!(rules.len(), 4);
    assert!(
        rules.iter().all(|rule| rule.method != HttpMethod::Post),
        "a read binding admits no POST"
    );
    for repository in ["acme/widgets", "acme/gadgets"] {
        for method in [HttpMethod::Get, HttpMethod::Head] {
            assert!(
                rules
                    .iter()
                    .any(|rule| rule.method == method
                        && rule.path == format!("/repos/{repository}/")),
                "{method:?} {repository}"
            );
        }
    }
}

#[test]
fn a_write_binding_locks_the_ref_to_the_branch_this_run_authorised() {
    // The forgery that matters: a run that talks its model into creating
    // `refs/heads/main` produces a request no rule admits, because the ONE
    // ref rule pins the exact value.
    let write = binding(&["acme/payments"], "write", Some("main"));
    let rules = rules(&write, Some(BRANCH));

    let refs = rules
        .iter()
        .find(|rule| rule.path == "/repos/acme/payments/git/refs")
        .expect("a write binding authors a ref rule");

    assert_eq!(refs.method, HttpMethod::Post);
    assert_eq!(refs.path_match, HttpPathMatch::Exact);
    assert_eq!(refs.json_fields.len(), 1);
    assert_eq!(refs.json_fields[0].name, "ref");
    assert_eq!(
        refs.json_fields[0].string_value.as_deref(),
        Some(format!("refs/heads/{BRANCH}").as_str())
    );
}

#[test]
fn a_pull_request_may_only_open_from_the_branch_into_the_base_as_a_draft() {
    let write = binding(&["acme/payments"], "write", Some("main"));
    let rules = rules(&write, Some(BRANCH));

    let pulls = rules
        .iter()
        .find(|rule| rule.path == "/repos/acme/payments/pulls")
        .expect("a write binding authors a pull rule");

    assert_eq!(pulls.path_match, HttpPathMatch::Exact);
    // All three locked together: head, base, and draft. Any one of them
    // left open is a Pull Request that can merge somewhere unreviewed.
    let locked: Vec<_> = pulls
        .json_fields
        .iter()
        .map(|field| {
            (
                field.name.as_ref(),
                field.string_value.as_deref(),
                field.boolean_value,
            )
        })
        .collect();
    assert_eq!(
        locked,
        vec![
            ("head", Some(BRANCH), None),
            ("base", Some("main"), None),
            ("draft", None, Some(true)),
        ]
    );
}

#[test]
fn object_endpoints_are_open_because_an_unreferenced_object_changes_nothing() {
    // Blobs and trees are invisible until a commit and a ref point at them, so
    // naming their fields would bound nothing. A commit is not on this list:
    // its content is open, its identity is not (the next test). What this pins
    // is that the open set is exactly two — a third open POST would be a
    // boundary nobody decided.
    let write = binding(&["acme/payments"], "write", Some("main"));
    let rules = rules(&write, Some(BRANCH));

    let open: Vec<_> = rules
        .iter()
        .filter(|rule| {
            rule.method == HttpMethod::Post
                && rule.json_fields.is_empty()
                && rule.permitted_fields.is_none()
        })
        .map(|rule| rule.path.to_string())
        .collect();
    assert_eq!(
        open,
        vec![
            "/repos/acme/payments/git/blobs",
            "/repos/acme/payments/git/trees",
        ]
    );
}

#[test]
fn a_rule_that_names_a_field_lists_every_field_a_run_may_send() {
    // The runner's matcher (`af_egress::origin`) admits no top-level key a
    // closed rule — one carrying `permitted_fields` — leaves out, so these
    // lists, beside each rule's locked fields, are what a run can send. A commit
    // carries no `author` or `committer`: the ref publishes whoever the commit
    // names. A pull carries no `issue`, which would turn an existing issue
    // into the Pull Request, and no `head_repo`, which would open it from
    // another repository's branch.
    let write = binding(&["acme/payments"], "write", Some("main"));
    let rules = rules(&write, Some(BRANCH));

    let permitted: Vec<(&str, Vec<&str>)> = rules
        .iter()
        .filter(|rule| rule.permitted_fields.is_some())
        .map(|rule| {
            (
                rule.path.as_ref(),
                rule.permitted_fields
                    .iter()
                    .flatten()
                    .map(AsRef::as_ref)
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        permitted,
        vec![
            (
                "/repos/acme/payments/git/commits",
                vec!["message", "tree", "parents"]
            ),
            ("/repos/acme/payments/git/refs", vec!["sha"]),
            (
                "/repos/acme/payments/pulls",
                vec!["title", "body", "maintainer_can_modify"]
            ),
            (
                "/repos/acme/payments/git/refs/heads/agentsfleet-repair/run-123",
                vec!["sha"]
            ),
        ]
    );
}

#[test]
fn every_write_post_is_matched_exactly_never_by_prefix() {
    // A prefix POST at `/git/refs` would admit paths BELOW it, and the ref
    // rule's whole purpose is that exactly one ref can be created.
    let write = binding(&["acme/payments"], "write", Some("main"));

    for rule in rules(&write, Some(BRANCH)) {
        if rule.method == HttpMethod::Post {
            assert_eq!(rule.path_match, HttpPathMatch::Exact, "{}", rule.path);
        }
    }
}

#[test]
fn a_write_binding_keeps_its_read_rules_too() {
    let write = binding(&["acme/payments"], "write", Some("main"));
    let rules = rules(&write, Some(BRANCH));

    // Two reads, five creations and one bounded update: a fleet can still
    // look at what it is pushing to.
    assert_eq!(rules.len(), 8);
    assert_eq!(
        rules
            .iter()
            .filter(|rule| rule.method == HttpMethod::Post)
            .count(),
        5
    );
}

#[test]
fn a_write_binding_this_cannot_bound_is_refused_by_kind() {
    let bounded = binding(&["acme/payments"], "write", Some("main"));
    let refused =
        build(&bounded, None, false).expect_err("an ordinary write without a branch is refused");
    assert!(
        refused.is_rejected(),
        "{DETAIL_NO_REPAIR_BRANCH} reads as a fault"
    );
    assert_eq!(refused.detail(), DETAIL_NO_REPAIR_BRANCH);
}

#[test]
fn a_durable_task_on_a_write_binding_gets_only_read_rules() {
    let write = binding(&["acme/payments"], "write", Some("main"));
    let origins = build(&write, None, true).expect("a durable task run stays read-only");
    let [origin] = origins.as_slice() else {
        panic!("one origin policy");
    };
    assert_eq!(origin.requests.len(), 2);
    assert!(
        origin
            .requests
            .iter()
            .all(|rule| matches!(rule.method, HttpMethod::Get | HttpMethod::Head))
    );
}

#[test]
fn a_write_binding_without_a_base_locks_head_and_draft_and_permits_base() {
    let unpinned = binding(&["acme/payments"], "write", None);
    let rules = rules(&unpinned, Some(BRANCH));
    let pulls = rules
        .iter()
        .find(|rule| rule.path == "/repos/acme/payments/pulls")
        .expect("a pull rule");
    let locked: Vec<_> = pulls
        .json_fields
        .iter()
        .map(|f| (f.name.as_ref(), f.string_value.as_deref(), f.boolean_value))
        .collect();
    assert_eq!(
        locked,
        vec![("head", Some(BRANCH), None), ("draft", None, Some(true))]
    );
    let permitted: Vec<&str> = pulls
        .permitted_fields
        .iter()
        .flatten()
        .map(AsRef::as_ref)
        .collect();
    assert_eq!(
        permitted,
        vec!["base", "title", "body", "maintainer_can_modify"]
    );
}

/// A write over several repositories locks the same set in each, using each
/// repository's own base when named.
#[test]
fn a_write_binding_over_several_repositories_locks_each_one() {
    let several = RepositoryBinding::parse(
        r#"{"repositories":["acme/payments","acme/widgets"],"access":"write","bases":{"acme/payments":"dev","acme/widgets":"main"}}"#,
    )
    .expect("parses");
    let rules = rules(&several, Some(BRANCH));

    assert_eq!(rules.len(), 16);
    for (repository, expected_base) in [("acme/payments", "dev"), ("acme/widgets", "main")] {
        let named = rules
            .iter()
            .filter(|rule| rule.path.contains(repository))
            .count();
        assert_eq!(named, 8, "{repository}");
        let pulls = rules
            .iter()
            .find(|rule| rule.path == format!("/repos/{repository}/pulls"))
            .expect("pull rule");
        assert!(
            pulls
                .json_fields
                .iter()
                .any(|f| f.name == "base" && f.string_value.as_deref() == Some(expected_base)),
            "{repository} base {expected_base}"
        );
    }
}

#[test]
fn a_read_binding_needs_no_branch_and_no_base() {
    let read = binding(&["acme/widgets"], "read", None);

    build(&read, None, false).expect("a read binding is always bounded");
}

mod slack;
