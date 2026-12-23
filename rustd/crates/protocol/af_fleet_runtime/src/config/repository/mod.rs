//! Which repositories a fleet's GitHub grant reaches, and how far.
//!
//! # Why this is not the trigger's repository list
//!
//! `Trigger::Webhook::repositories` is an INGRESS binding — which repositories
//! may wake the fleet. This is EGRESS — which its minted token may touch.
//! Overloading one for the other would mean every repository allowed to
//! trigger a fleet was also one that fleet could write to. They are separate
//! types here for that reason, not for tidiness.
//!
//! # Why a half-declared scope is refused
//!
//! A list with no access level does not know how far to reach; an access level
//! with no list does not know what to reach. Either would have to fall back to
//! the App installation's full scope across every repository it covers — which
//! is exactly what a scope exists to prevent. A GitHub grant always names one.

use std::collections::{BTreeMap, BTreeSet};

use garde::{Unvalidated, Valid};
use serde::Serialize;

use crate::config::raw;
use crate::error::{ErrorKind, Result};

/// Why a scope was refused.
const REASON_HALF_DECLARED: &str = "a GitHub scope names both `repositories` and `access`";
/// See [`REASON_HALF_DECLARED`].
const REASON_READ_WITH_BASE: &str = "a read binding opens no Pull Request, so it takes no base";
/// See [`REASON_HALF_DECLARED`].
const REASON_BOTH_BASES: &str = "a GitHub scope names either `base` or `bases`, not both";
/// See [`REASON_HALF_DECLARED`].
const REASON_UNLISTED_BASE: &str = "each entry in `bases` must name a bound repository";
/// See [`REASON_HALF_DECLARED`].
const REASON_REPEATED_BASE: &str =
    "each repository in `bases` is named once, compared without case";
/// See [`REASON_HALF_DECLARED`].
const REASON_REPEATED_REPOSITORY: &str =
    "each repository in `repositories` is named once, compared without case";

/// How far a fleet's repository credentials reach.
pub use crate::config::raw::Access;

/// Which repositories a fleet may reach, how far, and any named base per
/// repository.
///
/// A single `Access::Write` binding serves both ordinary draft-PR runs and
/// native durable-task runs; the run itself decides whether the runner gets a
/// write token or stays read-only behind the daemon publisher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryBinding {
    /// The repositories, as `owner/name`.
    repositories: Box<[Box<str>]>,
    /// How far the credentials reach.
    access: Access,
    /// Optional base branch per bound repository, keyed by the repository's
    /// stored spelling. Always empty for [`Access::Read`].
    bases: BTreeMap<Box<str>, Box<str>>,
}

impl RepositoryBinding {
    /// Narrows a runner-visible token to read-only without widening repository scope.
    #[must_use]
    pub fn read_only(&self) -> Self {
        Self {
            repositories: self.repositories.clone(),
            access: Access::Read,
            bases: BTreeMap::new(),
        }
    }

    /// Exact repository evidence reads never retain a fleet's wider token scope.
    #[must_use]
    pub fn read_repository(&self, repository: &str) -> Option<Self> {
        let held = self
            .repositories
            .iter()
            .find(|held| held.eq_ignore_ascii_case(repository))?;
        Some(Self {
            repositories: vec![held.clone()].into_boxed_slice(),
            access: Access::Read,
            bases: BTreeMap::new(),
        })
    }

    /// The repositories, as `owner/name`.
    #[must_use]
    pub fn repositories(&self) -> &[Box<str>] {
        &self.repositories
    }

    /// The access level alone, for readers that scope by it.
    #[must_use]
    pub const fn access(&self) -> Access {
        self.access
    }

    /// The named base branch for `repository`, compared without case.
    #[must_use]
    pub fn base_for(&self, repository: &str) -> Option<&str> {
        self.bases
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(repository))
            .map(|(_, base)| base.as_ref())
    }

    /// Every repository with an explicitly named base branch.
    #[must_use]
    pub const fn bases(&self) -> &BTreeMap<Box<str>, Box<str>> {
        &self.bases
    }

    /// Builds a checkout binding from configured `(repository, base_branch)` rows
    /// and a run-mode `Access` level. Returns `None` when `entries` is empty.
    #[must_use]
    pub fn from_configured(
        entries: impl IntoIterator<Item = (String, Option<String>)>,
        access: Access,
    ) -> Option<Self> {
        let mut repositories: Vec<Box<str>> = Vec::new();
        let mut bases: BTreeMap<Box<str>, Box<str>> = BTreeMap::new();
        for (repository, base_branch) in entries {
            let trimmed = repository.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(existing) = repositories
                .iter()
                .find(|held| held.eq_ignore_ascii_case(trimmed))
                .cloned()
            {
                if access == Access::Write
                    && let Some(branch) = base_branch
                        .as_deref()
                        .map(str::trim)
                        .filter(|b| !b.is_empty())
                {
                    bases.insert(existing, Box::from(branch));
                }
                continue;
            }
            let key: Box<str> = Box::from(trimmed);
            if access == Access::Write
                && let Some(branch) = base_branch
                    .as_deref()
                    .map(str::trim)
                    .filter(|b| !b.is_empty())
            {
                bases.insert(key.clone(), Box::from(branch));
            }
            repositories.push(key);
        }
        if repositories.is_empty() {
            return None;
        }
        Some(Self {
            repositories: repositories.into_boxed_slice(),
            access,
            bases,
        })
    }

    /// Builds a binding directly from its parts.
    ///
    /// Behind `test-util` (`M-TEST-UTIL`): the production door is
    /// [`Self::parse`] and it is the one that validates.
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn from_parts(repositories: Vec<Box<str>>, access: Access, base: Option<&str>) -> Self {
        let bases = match (access, base) {
            (Access::Write, Some(branch)) => repositories
                .iter()
                .map(|repo| (repo.clone(), Box::from(branch)))
                .collect(),
            _ => BTreeMap::new(),
        };
        Self {
            repositories: repositories.into_boxed_slice(),
            access,
            bases,
        }
    }

    /// Reads a GitHub scope: the JSON a run's access request carries, or the
    /// one a grant stored from [`Self::recorded`].
    ///
    /// # Errors
    /// A shape failure or an unknown key, a bound the scope broke, or
    /// `InvalidRepositoryBinding` for a half-declared scope, an invalid base
    /// pairing, or a repository `repositories` or `bases` names twice.
    pub fn parse(scope: &str) -> Result<Self> {
        let authored: raw::Scope = raw::strict(scope)?;
        Self::resolve(&Unvalidated::new(authored).validate()?)
    }

    /// Applies the rules serde and garde cannot know, to a scope whose
    /// bounds garde has already proved.
    fn resolve(authored: &Valid<raw::Scope>) -> Result<Self> {
        let (Some(list), Some(access)) = (authored.repositories.as_deref(), authored.access) else {
            return Err(refuse(REASON_HALF_DECLARED));
        };
        let repositories: Box<[Box<str>]> =
            list.iter().map(String::as_str).map(Box::from).collect();
        // One repository listed twice keys its base twice, and a scope recorded
        // from such a binding would not read back.
        let distinct: BTreeSet<String> =
            list.iter().map(|repo| repo.to_ascii_lowercase()).collect();
        if distinct.len() != repositories.len() {
            return Err(refuse(REASON_REPEATED_REPOSITORY));
        }
        let bases = match (authored.base.as_deref(), authored.bases.as_ref()) {
            (Some(_), Some(_)) => return Err(refuse(REASON_BOTH_BASES)),
            (Some(_), None) | (None, Some(_)) if access == Access::Read => {
                return Err(refuse(REASON_READ_WITH_BASE));
            }
            (Some(base), None) => {
                let branch = Box::<str>::from(base);
                repositories
                    .iter()
                    .map(|repo| (repo.clone(), branch.clone()))
                    .collect()
            }
            (None, Some(named)) => keyed_by_binding(&repositories, named)?,
            (None, None) => BTreeMap::new(),
        };
        Ok(Self {
            repositories,
            access,
            bases,
        })
    }

    /// Whether this approved binding already reaches everything `asked` asks
    /// for: every repository, write access when asked, and every base `asked`
    /// explicitly names.
    #[must_use]
    pub fn covers(&self, asked: &Self) -> bool {
        let repositories = asked.repositories.iter().all(|wanted| {
            self.repositories
                .iter()
                .any(|have| have.eq_ignore_ascii_case(wanted))
        });
        let access = match asked.access {
            Access::Read => true,
            Access::Write => {
                self.access == Access::Write
                    && asked
                        .bases
                        .iter()
                        .all(|(repo, wanted)| self.base_for(repo) == Some(wanted.as_ref()))
            }
        };
        repositories && access
    }

    /// This binding widened by `asked`, never narrowed: every repository of
    /// either, `Write` when either writes, and each repository's own base
    /// preserved (updating a repository's base only when `asked` explicitly
    /// names one for that repository).
    #[must_use]
    pub fn widened(&self, asked: &Self) -> Self {
        let mut repositories: Vec<Box<str>> = self.repositories.to_vec();
        for wanted in &asked.repositories {
            if !repositories
                .iter()
                .any(|have| have.eq_ignore_ascii_case(wanted))
            {
                repositories.push(wanted.clone());
            }
        }
        let access = match (self.access, asked.access) {
            (Access::Write, _) | (_, Access::Write) => Access::Write,
            (Access::Read, Access::Read) => Access::Read,
        };
        let bases = if access == Access::Write {
            let named = asked.bases.iter().map(|(repo, branch)| {
                let held = repositories
                    .iter()
                    .find(|have| have.eq_ignore_ascii_case(repo))
                    .unwrap_or(repo);
                (held.clone(), branch.clone())
            });
            // A `BTreeMap` collected from repeated keys keeps the last pair, so
            // a base `asked` names replaces this binding's own for that repository.
            self.bases.clone().into_iter().chain(named).collect()
        } else {
            self.bases.clone()
        };
        Self {
            repositories: repositories.into(),
            access,
            bases,
        }
    }

    /// This binding in the one shape a grant stores it in.
    ///
    /// Uses `"base"` when every bound repository shares one named base,
    /// `"bases"` when repositories carry distinct or partial bases, and omits
    /// both when no base is named.
    #[must_use]
    pub fn recorded(&self) -> Recorded<'_> {
        let uniform = self.uniform_base();
        Recorded {
            repositories: &self.repositories,
            access: self.access,
            base: uniform,
            bases: (uniform.is_none() && !self.bases.is_empty()).then_some(&self.bases),
        }
    }

    /// The single shared base when every bound repository carries the exact
    /// same named base.
    fn uniform_base(&self) -> Option<&str> {
        if self.bases.len() != self.repositories.len() {
            return None;
        }
        let mut values = self.bases.values();
        let first = values.next()?;
        values.all(|other| other == first).then_some(first.as_ref())
    }
}

/// A scope refused for `reason`, one of the `REASON_*` sentences above.
fn refuse(reason: &'static str) -> crate::Error {
    ErrorKind::InvalidRepositoryBinding { reason }.into()
}

/// Keys each `bases` entry by the stored spelling of the repository it names.
///
/// # Errors
/// `InvalidRepositoryBinding` for an entry naming no bound repository, or for
/// two entries naming one repository, as `acme/a` and `ACME/A` do; read as
/// one, the base a write run targets would be whichever entry sorted last.
fn keyed_by_binding(
    repositories: &[Box<str>],
    named: &raw::Bases,
) -> Result<BTreeMap<Box<str>, Box<str>>> {
    let keyed: BTreeMap<Box<str>, Box<str>> = named
        .0
        .iter()
        .map(|entry| {
            let held = repositories
                .iter()
                .find(|listed| listed.eq_ignore_ascii_case(&entry.repository))
                .ok_or_else(|| refuse(REASON_UNLISTED_BASE))?;
            Ok((held.clone(), Box::from(entry.branch.as_str())))
        })
        .collect::<Result<_>>()?;
    if keyed.len() != named.0.len() {
        return Err(refuse(REASON_REPEATED_BASE));
    }
    Ok(keyed)
}

/// A binding as a grant records it: the scope approved, which
/// [`RepositoryBinding::parse`] reads back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Recorded<'a> {
    /// The repositories, verbatim. Case is preserved; matchers compare
    /// case-insensitively.
    repositories: &'a [Box<str>],
    /// How far the approved reach goes.
    access: Access,
    /// Shared base when every bound repository names the same one.
    #[serde(skip_serializing_if = "Option::is_none")]
    base: Option<&'a str>,
    /// Per-repository bases when repositories name different or partial bases.
    #[serde(skip_serializing_if = "Option::is_none")]
    bases: Option<&'a BTreeMap<Box<str>, Box<str>>>,
}

#[cfg(test)]
mod bases_tests;
#[cfg(test)]
mod tests;
