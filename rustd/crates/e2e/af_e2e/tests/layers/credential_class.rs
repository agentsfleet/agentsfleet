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

/// The type whose variants name a credential class.
const CLASS: &str = "PersonCredential";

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

/// Whether `attrs` mark an item compiled only for tests.
fn is_test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| match &attr.meta {
        syn::Meta::List(list) => list.path.is_ident("cfg") && list.tokens.to_string() == "test",
        syn::Meta::Path(_) | syn::Meta::NameValue(_) => false,
    })
}

/// Walks a file's items, skipping test-only ones, and records whether any
/// path or import names a variant of the class.
#[derive(Default)]
struct ClassBranch {
    found: bool,
}

// Each method keeps the trait's own parameter name, `i`.
impl<'ast> syn::visit::Visit<'ast> for ClassBranch {
    fn visit_item_mod(&mut self, i: &'ast syn::ItemMod) {
        if !is_test_only(&i.attrs) {
            syn::visit::visit_item_mod(self, i);
        }
    }

    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        if !is_test_only(&i.attrs) {
            syn::visit::visit_item_fn(self, i);
        }
    }

    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        if !is_test_only(&i.attrs) {
            syn::visit::visit_item_impl(self, i);
        }
    }

    fn visit_item_use(&mut self, i: &'ast syn::ItemUse) {
        if !is_test_only(&i.attrs) {
            syn::visit::visit_item_use(self, i);
        }
    }

    fn visit_path(&mut self, i: &'ast syn::Path) {
        let mut segments = i.segments.iter().peekable();
        while let Some(segment) = segments.next() {
            if segment.ident == CLASS && segments.peek().is_some() {
                self.found = true;
            }
        }
        syn::visit::visit_path(self, i);
    }

    /// A macro's arguments stay tokens, so `matches!(c, PersonCredential::X)`
    /// is read from the token text, which spaces a path as `A :: B`.
    fn visit_macro(&mut self, i: &'ast syn::Macro) {
        if i.tokens.to_string().contains(&format!("{CLASS} ::")) {
            self.found = true;
        }
        syn::visit::visit_macro(self, i);
    }

    fn visit_use_path(&mut self, i: &'ast syn::UsePath) {
        if i.ident == CLASS {
            self.found = true;
        }
        syn::visit::visit_use_path(self, i);
    }
}

/// Whether the non-test code in `text` names a credential class. Source that
/// does not parse counts as naming one, so the rule never passes code it
/// could not read.
pub(crate) fn names_a_class(text: &str) -> bool {
    let Ok(file) = syn::parse_file(text) else {
        return true;
    };
    let mut branch = ClassBranch::default();
    syn::visit::Visit::visit_file(&mut branch, &file);
    branch.found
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
    let branch = "fn f(c: &X) { match c { PersonCredential::TenantApiKey => {} _ => {} } }";
    let tested =
        "fn f() {}\n#[cfg(test)]\nmod tests { const C: X = PersonCredential::CliCredential; }";
    let early = "#[cfg(test)]\nmod tests;\nfn f(c: &X) -> bool { matches!(c, PersonCredential::TenantApiKey) }";
    let imported = "use afd_auth::principal::PersonCredential::{CliCredential, TenantApiKey};";
    let named = "use afd_auth::principal::PersonCredential;\nfn f(_: &PersonCredential) {}";
    let files = [
        ("crates/daemon/afd_x/src/access.rs", branch),
        ("crates/daemon/afd_x/src/quiet.rs", tested),
        ("crates/daemon/afd_x/src/early.rs", early),
        ("crates/daemon/afd_x/src/imported.rs", imported),
        ("crates/daemon/afd_x/src/named.rs", named),
        ("crates/daemon/afd_x/src/handler/tests.rs", branch),
        ("crates/daemon/afd_x/tests/suite.rs", branch),
        ("crates/daemon/afd_x/src/access.sql", branch),
    ];
    assert_eq!(
        class_sites(files),
        [
            "crates/daemon/afd_x/src/access.rs",
            "crates/daemon/afd_x/src/early.rs",
            "crates/daemon/afd_x/src/imported.rs",
        ]
    );
}

#[test]
fn test_only_items_are_skipped_and_unreadable_source_is_named() {
    let test_fn =
        "#[cfg(test)]\nfn t(c: &X) -> bool { matches!(c, PersonCredential::CliCredential) }";
    let test_impl = "#[cfg(test)]\nimpl X { const C: Y = PersonCredential::CliCredential; }";
    let test_use = "#[cfg(test)]\nuse afd_auth::principal::PersonCredential::CliCredential;";
    let branch = "fn f(c: &X) { match c { PersonCredential::TenantApiKey => {} _ => {} } }";
    let files = [
        ("crates/daemon/afd_x/src/test_fn.rs", test_fn),
        ("crates/daemon/afd_x/src/test_impl.rs", test_impl),
        ("crates/daemon/afd_x/src/test_use.rs", test_use),
        ("crates/daemon/afd_x/src/access_tests.rs", branch),
        ("crates/daemon/afd_x/src/broken.rs", "fn f( {"),
    ];
    assert_eq!(class_sites(files), ["crates/daemon/afd_x/src/broken.rs"]);
}
