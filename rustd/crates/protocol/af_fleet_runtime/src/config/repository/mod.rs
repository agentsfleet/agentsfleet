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

use std::collections::BTreeMap;

use garde::Validate as _;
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
    /// `InvalidRepositoryBinding` for a half-declared scope or invalid base
    /// pairing.
    pub fn parse(scope: &str) -> Result<Self> {
        let authored: raw::Scope = raw::strict(scope)?;
        authored.validate()?;
        Self::resolve(authored)
    }

    /// Applies the rules serde and garde cannot know.
    fn resolve(authored: raw::Scope) -> Result<Self> {
        let refuse = |reason| ErrorKind::InvalidRepositoryBinding { reason }.into();
        let (Some(list), Some(access)) = (authored.repositories, authored.access) else {
            return Err(refuse(REASON_HALF_DECLARED));
        };
        if authored.base.is_some() && authored.bases.is_some() {
            return Err(refuse(REASON_BOTH_BASES));
        }
        if access == Access::Read && (authored.base.is_some() || authored.bases.is_some()) {
            return Err(refuse(REASON_READ_WITH_BASE));
        }
        let repositories: Box<[Box<str>]> = list.into_iter().map(Into::into).collect();
        let mut bases = BTreeMap::new();
        if let Some(base) = authored.base {
            let branch: Box<str> = base.into();
            for repo in &repositories {
                bases.insert(repo.clone(), branch.clone());
            }
        } else if let Some(named) = authored.bases {
            for (repo, branch) in named {
                let Some(canonical) = repositories
                    .iter()
                    .find(|listed| listed.eq_ignore_ascii_case(&repo))
                else {
                    return Err(refuse(REASON_UNLISTED_BASE));
                };
                bases.insert(canonical.clone(), branch.into());
            }
        }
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
        let mut bases = self.bases.clone();
        if access == Access::Write {
            for (repo, branch) in &asked.bases {
                let canonical = repositories
                    .iter()
                    .find(|have| have.eq_ignore_ascii_case(repo))
                    .cloned()
                    .unwrap_or_else(|| repo.clone());
                bases.insert(canonical, branch.clone());
            }
        }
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
mod tests;
