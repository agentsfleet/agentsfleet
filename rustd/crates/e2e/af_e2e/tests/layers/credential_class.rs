//! One person, three credentials: a browser session, a terminal credential and
//! an API key reach the same workspaces, so only the sites below may branch on
//! which one a request carried. They are the credential's own definition and
//! resolution, the class policies that guard what each may do, and the labels
//! that record which one acted (`docs/AUTH.md`, "One person, three
//! credentials"). A branch anywhere else is a second access rule.

use std::path::Path;

use crate::sources;
use crate::workspace::{read, rustd};

/// The non-test files allowed to name a credential class.
pub(crate) const SITES: [&str; 6] = [
    "crates/daemon/afd_auth/src/authenticate.rs",
    "crates/daemon/afd_auth/src/principal.rs",
    "crates/daemon/afd_http/src/auth/person.rs",
    "crates/daemon/afd_api_tenant/src/handler/fleet/native/create.rs",
    "crates/daemon/afd_api_tenant/src/handler/fleet/message_steer/mod.rs",
    "crates/daemon/afd_api_tenant/src/handler/tenant/identity.rs",
];

/// What a branch on the class names.
const VARIANT: &str = "PersonCredential::";
/// Where a file's inline test module starts; a test may build any class.
const TEST_MODULE: &str = "#[cfg(test)]";

/// Whether `path` names a Rust source file.
fn is_rust(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
}

/// Whether `path` (relative to `rustd/`) is test code as a whole.
fn is_test_file(path: &str) -> bool {
    path.contains("/tests/") || path.ends_with("/tests.rs") || path.ends_with("_tests.rs")
}

/// Whether the non-test part of `text` names a credential class.
pub(crate) fn names_a_class(text: &str) -> bool {
    let code = text.split(TEST_MODULE).next().unwrap_or_default();
    code.contains(VARIANT)
}

/// Each `.rs` file among `files` (path, text) whose non-test code names a
/// credential class.
pub(crate) fn class_sites<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<String> {
    files
        .into_iter()
        .filter(|(path, text)| is_rust(path) && !is_test_file(path) && names_a_class(text))
        .map(|(path, _)| path.to_owned())
        .collect()
}

#[test]
fn only_the_named_sites_branch_on_the_credential_class() {
    let root = rustd();
    let sources: Vec<(String, String)> = sources::crate_files()
        .into_iter()
        .filter(|path| is_rust(path) && !is_test_file(path))
        .map(|path| {
            let text = read(&root.join(&path));
            (path, text)
        })
        .collect();
    let found = class_sites(sources.iter().map(|(p, t)| (p.as_str(), t.as_str())));

    let unlisted: Vec<&String> = found
        .iter()
        .filter(|path| !SITES.contains(&path.as_str()))
        .collect();
    assert!(
        unlisted.is_empty(),
        "these branch on the credential class outside the named sites: {unlisted:#?}"
    );
    let stale: Vec<&str> = SITES
        .into_iter()
        .filter(|site| !found.iter().any(|path| path.as_str() == *site))
        .collect();
    assert!(
        stale.is_empty(),
        "these named sites no longer name a class; drop them from the list: {stale:#?}"
    );
}

#[test]
fn a_new_credential_class_branch_is_named() {
    let branch = "match credential { PersonCredential::TenantApiKey => {} _ => {} }";
    let tested =
        "fn f() {}\n#[cfg(test)]\nmod tests { const C: X = PersonCredential::CliCredential; }";
    let files = [
        ("crates/daemon/afd_x/src/access.rs", branch),
        ("crates/daemon/afd_x/src/quiet.rs", tested),
        ("crates/daemon/afd_x/src/handler/tests.rs", branch),
        ("crates/daemon/afd_x/tests/suite.rs", branch),
        ("crates/daemon/afd_x/src/access.sql", branch),
    ];
    assert_eq!(class_sites(files), ["crates/daemon/afd_x/src/access.rs"]);
}
