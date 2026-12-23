//! Which repositories a run's workspace holds, and where each lands.
//!
//! The supervisor clones exactly these before the turn runs, the prompt says
//! where they are, and the `git` tool runs in the one it finds: all three ask
//! this module, so they cannot disagree about a run.

use af_validate::rules::{charset, not_relative};
use af_wire::policy::ExecutionPolicy;
use garde::Validate as _;

use crate::catalog;
use crate::error::{self, Result};
use crate::runtime::Runtime;

/// The integration a repository's token is minted from; the daemon's
/// `afd_gate` spells its own constant alike.
pub const CREDENTIAL_GITHUB: &str = "github";
/// The one character between a repository's owner and its name.
const OWNER_SEPARATOR: char = '/';

/// One repository a run's workspace holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checkout<'p> {
    /// Hosting provider (`github`, `gitlab`, ...).
    pub provider: &'p str,
    /// Optional connector-supplied clone origin URL (for private/self-hosted instances).
    pub origin: Option<&'p str>,
    /// `owner/name`, as the binding spells it.
    pub repository: &'p str,
    /// The owner part.
    pub owner: &'p str,
    /// The name part, which is also its directory under the workspace.
    pub name: &'p str,
    /// The branch checked out; `None` for a read binding, which names none,
    /// so the supervisor checks out the repository's default branch.
    pub base: Option<&'p str>,
}

/// Whether `policy` offers at least one tool that executes inside a sandbox.
#[must_use]
pub fn uses_sandbox(policy: &ExecutionPolicy<'_>) -> bool {
    policy.tools.iter().any(|tool| {
        catalog::published(tool).is_some_and(|entry| entry.runtime() == Runtime::Sandbox)
    })
}

/// The repositories a run under `policy` gets checked out: every bound one
/// when an offered tool runs in the sandbox, where it works in the workspace,
/// and none for a run that starts no sandbox.
///
/// # Errors
/// A bound name that is not `owner/name` of plain path segments, or two bound
/// names that would land in one directory: the run is refused rather than
/// cloned somewhere else.
pub fn checkouts<'p>(policy: &'p ExecutionPolicy<'_>) -> Result<Vec<Checkout<'p>>> {
    let in_sandbox = uses_sandbox(policy);
    let Some(binding) = policy.repository_binding.as_ref().filter(|_| in_sandbox) else {
        return Ok(Vec::new());
    };
    let found: Vec<Checkout<'p>> = binding
        .repositories
        .iter()
        .map(|repository| {
            let mut entry = checkout(
                binding.provider_for(repository),
                repository,
                binding.base_for(repository),
            )?;
            entry.origin = binding.origin_for(repository);
            Ok(entry)
        })
        .collect::<Result<_>>()?;
    match sharing_a_directory(&found) {
        Some((first, second)) => Err(error::shared_directory(first, second)),
        None => Ok(found),
    }
}

/// The first two of `found` that would land in one directory, if any do.
fn sharing_a_directory<'p>(found: &[Checkout<'p>]) -> Option<(&'p str, &'p str)> {
    found.iter().enumerate().find_map(|(index, first)| {
        found
            .get(index + 1..)?
            .iter()
            .find(|second| second.name == first.name)
            .map(|second| (first.repository, second.repository))
    })
}

/// `repository` on `provider` at `base`, split into its validated owner and name.
///
/// GitHub repositories require two segments (`owner/name`); other forges (such as
/// GitLab) allow nested group paths (`group/subgroup/project`).
///
/// # Errors
/// Returns [`error::invalid_repository`] when `provider` or `repository` is not
/// valid plain path segments.
pub fn checkout<'p>(
    provider: &'p str,
    repository: &'p str,
    base: Option<&'p str>,
) -> Result<Checkout<'p>> {
    if !segment(provider) {
        return Err(error::invalid_repository(repository));
    }
    let split = if provider.eq_ignore_ascii_case(CREDENTIAL_GITHUB) {
        repository
            .split_once(OWNER_SEPARATOR)
            .filter(|(owner, name)| segment(owner) && segment(name))
    } else {
        repository
            .rsplit_once(OWNER_SEPARATOR)
            .filter(|(owner, name)| {
                !owner.is_empty() && owner.split(OWNER_SEPARATOR).all(segment) && segment(name)
            })
    };
    let (owner, name) = split.ok_or_else(|| error::invalid_repository(repository))?;
    Ok(Checkout {
        provider,
        origin: None,
        repository,
        owner,
        name,
        base,
    })
}

/// One half of an `owner/name` binding: a plain path segment of the characters
/// an owner or a repository name may hold on GitHub.
///
/// No upper bound on its length: a binding the daemon accepted is cloned as
/// it is named, and the refusal here guards the path, not the vendor's limit.
/// `.` and `..` are refused because the segment becomes a directory under the
/// workspace, where they would stand still or climb out of it.
#[derive(Debug, garde::Validate)]
#[garde(transparent)]
struct Segment<'a>(
    #[garde(
        length(bytes, min = 1),
        custom(charset(is_segment_char)),
        custom(not_relative)
    )]
    &'a str,
);

/// Whether `part` is one [`Segment`].
fn segment(part: &str) -> bool {
    Segment(part).validate().is_ok()
}

/// Whether `character` may appear in an owner or a repository name.
const fn is_segment_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
}

#[cfg(test)]
mod tests;
