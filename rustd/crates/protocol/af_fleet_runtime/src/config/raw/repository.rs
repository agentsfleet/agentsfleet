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
    #[garde(dive)]
    pub(crate) bases: Option<Bases>,
}

/// `bases` as authored: a JSON object from each repository to its base branch.
//
// Read as entries because garde bounds a map's values and never its keys; as an
// entry, the repository carries the bound `repositories` declares. A report
// names an entry by its position in key order, never by its key, so an
// oversized key does not ride the report.
#[derive(Debug, Deserialize, Validate)]
#[serde(from = "BTreeMap<String, String>")]
#[garde(transparent)]
pub(crate) struct Bases(#[garde(dive)] pub(crate) Vec<Base>);

/// One `bases` entry: a repository and the branch its Pull Requests target.
#[derive(Debug, Validate)]
pub(crate) struct Base {
    /// The repository, as `owner/name`.
    #[garde(length(chars, min = 1, max = MAX_REPOSITORY_LEN), custom(is_repository))]
    pub(crate) repository: String,
    /// Its base branch.
    #[garde(length(chars, min = 1, max = MAX_BASE_BRANCH_LEN), custom(is_branch_name))]
    pub(crate) branch: String,
}

impl From<BTreeMap<String, String>> for Bases {
    fn from(named: BTreeMap<String, String>) -> Self {
        Self(
            named
                .into_iter()
                .map(|(repository, branch)| Base { repository, branch })
                .collect(),
        )
    }
}
