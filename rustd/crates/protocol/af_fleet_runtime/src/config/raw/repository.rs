//! A GitHub grant's repository scope, as a fleet requests it and a grant stores it.

use std::collections::BTreeMap;

use garde::Validate;
use serde::{Deserialize, Serialize};

use super::predicate::{is_branch_name, is_repository};
use super::{MAX_BASE_BRANCH_LEN, MAX_REPOSITORY_LEN};

/// How far a fleet's repository credentials reach.
//
// Two values and no third: a scope that names no access level mints nothing,
// rather than inheriting the installation's full permission set. `Serialize`
// as well as `Deserialize`, and through the SAME rename: a grant stores the
// approved reach and the write mint compares against it, so the two
// directions agree on the spelling by construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// Read repository contents and history.
    Read,
    /// Everything `read` allows, plus draft pull requests and native task publication.
    Write,
}

/// The scope a GitHub grant names: which repositories, how far, and any named
/// base branch per repository. Every key is the one [`crate::config::Recorded`]
/// writes, so a stored scope reads back through this same type.
#[derive(Debug, Deserialize, Validate)]
pub(crate) struct Scope {
    /// The repositories, as `owner/name`.
    // Refuses an empty list: a scope that names nothing is not "every
    // repository", and a token scoped to nothing cannot mint.
    #[garde(inner(
        length(min = 1),
        inner(length(chars, min = 1, max = MAX_REPOSITORY_LEN), custom(is_repository))
    ))]
    pub(crate) repositories: Option<Vec<String>>,
    /// How far those credentials reach.
    #[garde(skip)]
    pub(crate) access: Option<Access>,
    /// One base branch shared by every listed repository. Optional on `write`,
    /// refused on `read`.
    #[garde(inner(length(chars, min = 1, max = MAX_BASE_BRANCH_LEN), custom(is_branch_name)))]
    pub(crate) base: Option<String>,
    /// Per-repository base branches when repositories target different bases.
    /// Optional on `write`, refused on `read` or beside `base`.
    #[garde(inner(custom(is_repository_bases)))]
    pub(crate) bases: Option<BTreeMap<String, String>>,
}

/// Validates every `(repository, branch)` entry of `bases` with the same
/// predicates that guard `repositories` and `base`.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde custom predicates take `&Context`"
)]
fn is_repository_bases(entries: &BTreeMap<String, String>, (): &()) -> garde::Result {
    for (repository, base) in entries {
        let repo_chars = repository.chars().count();
        if repo_chars == 0 || repo_chars > MAX_REPOSITORY_LEN {
            return Err(garde::Error::new("repository name is out of bounds"));
        }
        is_repository(repository, &())?;
        let base_chars = base.chars().count();
        if base_chars == 0 || base_chars > MAX_BASE_BRANCH_LEN {
            return Err(garde::Error::new("base branch name is out of bounds"));
        }
        is_branch_name(base, &())?;
    }
    Ok(())
}
