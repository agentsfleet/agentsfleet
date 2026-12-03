//! Writing a bound repository — blobs and trees freely, a commit without an
//! identity of its own, the ref and the Pull Request locked to exactly what
//! this run authorised.
//!
//! # A scoped token bounds WHERE, not WHAT
//!
//! A minted GitHub token scoped to one repository can force-push to `main` as
//! easily as it can open a draft Pull Request. These rules are the second
//! boundary, and they are where the approval a human gave becomes enforceable:
//! the grant says "one branch, one draft Pull Request in each bound repository",
//! and the only way that sentence is true is if no other request is admitted.
//!
//! # Blobs and trees are open; the ref is not
//!
//! Blobs and trees are UNREFERENCED until something points at them, so
//! creating one changes nothing an observer can see and locking their fields
//! would bound nothing real. Publishing is the ref creation — so that is the
//! rule that pins an exact value, and `/pulls` pins three.
//!
//! A commit is open in its content and not in its identity: the ref that
//! publishes it publishes the author and committer it names, so its rule names
//! the three fields a commit needs and GitHub records the App as both.
//!
//! # Every locked rule names what it sends
//!
//! A rule that locks a field also lists the fields it permits beside it, and
//! the matcher admits no other key and no query string
//! (`af_wire::policy::HttpRequestRule`). Locking `draft` bounds nothing if an
//! unlocked key can turn an existing issue into the Pull Request, or point it
//! at another repository's branch.

use af_fleet_runtime::config::RepositoryBinding;
use af_wire::policy::repository::{
    self, COMMITS_PATH, FIELD_BASE, FIELD_BODY, FIELD_DRAFT, FIELD_FORCE, FIELD_HEAD,
    FIELD_MAINTAINER_CAN_MODIFY, FIELD_MESSAGE, FIELD_PARENTS, FIELD_REF, FIELD_SHA, FIELD_TITLE,
    FIELD_TREE, PULLS_PATH, REFS_HEADS, REFS_PATH,
};
use af_wire::policy::{HttpJsonFieldRule, HttpMethod, HttpPathMatch, HttpRequestRule};

use super::DETAIL_NO_REPAIR_BRANCH;
use crate::error::{Result, rejected};

/// The endpoints a write binding may POST to with nothing locked.
///
/// See the module note: an unreferenced object is invisible until a ref points
/// at it. What this list bounds is that the OPEN set is exactly these two — a
/// third would be a boundary nobody decided.
const OPEN_OBJECT_PATHS: [&str; 2] = ["/git/blobs", "/git/trees"];

/// What a commit may carry: its content, and no identity of its own.
const COMMIT_FIELDS: [&str; 3] = [FIELD_MESSAGE, FIELD_TREE, FIELD_PARENTS];

/// What a ref creation may carry beside the ref it is locked to.
const REF_FIELDS: [&str; 1] = [FIELD_SHA];

/// What a Pull Request may carry beside its three locked fields when `base` is locked.
const PULL_FIELDS: [&str; 3] = [FIELD_TITLE, FIELD_BODY, FIELD_MAINTAINER_CAN_MODIFY];

/// What a Pull Request may carry beside `head` and `draft` when no `base` was pinned.
const PULL_FIELDS_WITH_BASE: [&str; 4] = [
    FIELD_BASE,
    FIELD_TITLE,
    FIELD_BODY,
    FIELD_MAINTAINER_CAN_MODIFY,
];

/// The requests a write binding admits, beyond its reads: the same locked set
/// for each bound repository, using each repository's own base when named.
///
/// # Errors
/// A rejection when the binding names no branch for its run to write on:
/// the only default would be any branch.
pub(super) fn rules<'a>(
    binding: &RepositoryBinding,
    repair_branch: Option<&str>,
) -> Result<Vec<HttpRequestRule<'a>>> {
    let branch = repair_branch.ok_or_else(|| rejected(DETAIL_NO_REPAIR_BRANCH))?;
    // Every rule names its repository in its path, so each bound repository
    // gets its own locked set and no request reaches one outside the binding.
    Ok(binding
        .repositories()
        .iter()
        .flat_map(|repository| repository_rules(repository, binding.base_for(repository), branch))
        .collect())
}

/// One repository's locked set: its objects, the run's branch, and one draft
/// Pull Request from that branch (into `base` when pinned).
fn repository_rules<'a>(
    repository: &str,
    base: Option<&str>,
    branch: &str,
) -> Vec<HttpRequestRule<'a>> {
    let mut rules: Vec<HttpRequestRule<'a>> = OPEN_OBJECT_PATHS
        .iter()
        .map(|suffix| exact_post(repository, suffix, Vec::new(), None))
        .collect();

    rules.push(exact_post(
        repository,
        COMMITS_PATH,
        Vec::new(),
        Some(&COMMIT_FIELDS),
    ));
    rules.push(exact_post(
        repository,
        REFS_PATH,
        vec![locked(FIELD_REF, format!("{REFS_HEADS}{branch}"))],
        Some(&REF_FIELDS),
    ));
    let mut pull_locked = vec![locked(FIELD_HEAD, branch.to_owned())];
    let permitted: &[&'static str] = if let Some(base) = base {
        pull_locked.push(locked(FIELD_BASE, base.to_owned()));
        &PULL_FIELDS
    } else {
        &PULL_FIELDS_WITH_BASE
    };
    pull_locked.push(HttpJsonFieldRule {
        name: FIELD_DRAFT.into(),
        string_value: None,
        boolean_value: Some(true),
    });
    rules.push(exact_post(
        repository,
        PULLS_PATH,
        pull_locked,
        Some(permitted),
    ));
    rules.push(ref_update(repository, branch));
    rules
}

/// One POST admitted at an exact path, with `fields` locked and `permitted`
/// admitted beside them. `permitted` present closes the rule to those keys;
/// absent leaves an open object path open to any body.
///
/// Exact rather than prefix, unlike the read rules: a prefix at `/git/refs`
/// would admit paths beneath it, and this rule's whole purpose is that exactly
/// one ref can be created.
fn exact_post<'a>(
    repository: &str,
    suffix: &str,
    fields: Vec<HttpJsonFieldRule<'a>>,
    permitted: Option<&[&'static str]>,
) -> HttpRequestRule<'a> {
    HttpRequestRule {
        method: HttpMethod::Post,
        path: repository::path(repository, suffix).into(),
        path_match: HttpPathMatch::Exact,
        json_fields: fields,
        permitted_fields: permitted.map(|names| names.iter().map(|&name| name.into()).collect()),
    }
}

/// A rule pinning `name` to exactly `value`.
fn locked<'a>(name: &'static str, value: String) -> HttpJsonFieldRule<'a> {
    HttpJsonFieldRule {
        name: name.into(),
        string_value: Some(value.into()),
        boolean_value: None,
    }
}

/// A continuation can only fast-forward the current event-owned branch.
fn ref_update<'a>(repository: &str, branch: &str) -> HttpRequestRule<'a> {
    HttpRequestRule {
        method: HttpMethod::Patch,
        path: repository::path(repository, &format!("{REFS_PATH}/heads/{branch}")).into(),
        path_match: HttpPathMatch::Exact,
        json_fields: vec![HttpJsonFieldRule {
            name: FIELD_FORCE.into(),
            string_value: None,
            boolean_value: Some(false),
        }],
        permitted_fields: Some(vec![FIELD_SHA.into()]),
    }
}
