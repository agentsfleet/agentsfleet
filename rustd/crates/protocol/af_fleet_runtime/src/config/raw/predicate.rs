//! The shape rules garde calls back into.
//!
//! Every function here is a `custom` predicate on a field of the schema, and
//! every one of them takes `&String` and `&()` because that is garde's
//! callback contract — not a choice this crate made. Both lints below fire on
//! that signature and would keep firing however the bodies were written, so
//! the expectation is stated ONCE for the module rather than copied onto each
//! function: this file exists for nothing else, so a module-wide statement is
//! exactly as narrow as three per-function ones and cannot fall out of step
//! with them.

#![expect(
    clippy::ptr_arg,
    clippy::trivially_copy_pass_by_ref,
    reason = "these signatures are garde's `custom` callback contract, not this crate's choice"
)]

use super::{REASON_NOT_REPOSITORY, REASON_RESERVED_SOURCE, REASON_WHITESPACE};
use crate::config::trigger::WEBHOOK_SOURCE_APPROVAL;

/// Refuses an entry carrying whitespace.
///
/// Every one of these is a header name, host, path, event or tool that reaches
/// a comparison or a command line, where an embedded space is either a silent
/// mismatch or a second argument.
pub(super) fn is_token(entry: &String, (): &()) -> garde::Result {
    if carries_whitespace(entry) {
        return Err(garde::Error::new(REASON_WHITESPACE));
    }
    Ok(())
}

/// Refuses the one webhook source name a literal route already answers.
///
/// A webhook's source is the last segment of its trigger's address,
/// `/v1/webhooks/{fleet_id}/{source}`, and `/v1/webhooks/{fleet_id}/approval`
/// is the approval-decision route (`afd_http::route::webhook`), which the
/// router matches first. A trigger named `approval` would be handed an address
/// that delivers its events somewhere else.
pub(super) fn is_not_reserved_source(source: &String, (): &()) -> garde::Result {
    if source == WEBHOOK_SOURCE_APPROVAL {
        return Err(garde::Error::new(REASON_RESERVED_SOURCE));
    }
    Ok(())
}

/// Refuses an entry that is not an `owner/name` repository.
///
/// Exactly one separator with valid slug segments on each side: `owner/`,
/// `/name`, `owner/name/extra`, path traversal (`..`), and URL/control
/// metacharacters are all refused.
pub(super) fn is_repository(entry: &String, (): &()) -> garde::Result {
    match entry.split_once('/') {
        Some((owner, name)) if !owner.is_empty() && !name.is_empty() && !name.contains('/') => {
            if carries_whitespace(entry) {
                return Err(garde::Error::new(REASON_WHITESPACE));
            }
            if is_repo_segment(owner) && is_repo_segment(name) {
                Ok(())
            } else {
                Err(garde::Error::new(REASON_NOT_REPOSITORY))
            }
        }
        _ => Err(garde::Error::new(REASON_NOT_REPOSITORY)),
    }
}

fn is_repo_segment(segment: &str) -> bool {
    segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Whether `entry` carries whitespace anywhere.
///
/// A `&str` helper so both predicates above have bodies that would work with a
/// slice; the `&String` in their signatures is garde's contract alone.
fn carries_whitespace(entry: &str) -> bool {
    entry.contains(char::is_whitespace)
}

/// Bytes a git ref may never contain, beyond the control range.
const FORBIDDEN_REF_BYTES: &str = "~^:?*[\\";
/// Sequences a git ref may never contain.
const FORBIDDEN_REF_SEQUENCES: [&str; 3] = ["..", "//", "@{"];
/// The suffix a git ref may never end with.
const FORBIDDEN_REF_SUFFIX: &str = ".lock";
/// Why a base branch was refused.
const REASON_NOT_BRANCH: &str = "it is not a git branch name";

/// Refuses a base branch that could reach outside itself.
///
/// git's own rules for a ref component, kept because the value reaches a git
/// command line: a name that slips a `..` or an `@{` past here is a reference
/// to something other than the branch an operator authorised.
pub(super) fn is_branch_name(base: &String, (): &()) -> garde::Result {
    let ends_cleanly = !base.starts_with('/')
        && !base.starts_with('-')
        && !base.ends_with('/')
        && !base.ends_with('.')
        && !base.ends_with(FORBIDDEN_REF_SUFFIX);
    let no_sequences = !FORBIDDEN_REF_SEQUENCES
        .iter()
        .any(|forbidden| base.contains(forbidden));
    let bytes_allowed = base
        .bytes()
        .all(|byte| byte > 0x20 && byte != 0x7f && !FORBIDDEN_REF_BYTES.contains(char::from(byte)));

    if ends_cleanly && no_sequences && bytes_allowed {
        return Ok(());
    }
    Err(garde::Error::new(REASON_NOT_BRANCH))
}

#[cfg(test)]
mod tests {
    use super::{is_branch_name, is_not_reserved_source, is_repository, is_token};

    #[test]
    fn token_and_reserved_source_predicates_refuse_invalid_values() {
        assert!(is_token(&"has space".to_owned(), &()).err().is_some());
        assert!(
            is_not_reserved_source(&"approval".to_owned(), &())
                .err()
                .is_some()
        );
        for bad_repo in ["../escape", "owner/..", "owner/repo?q=1", "owner/repo#frag"] {
            assert!(
                is_repository(&bad_repo.to_owned(), &()).err().is_some(),
                "must refuse {bad_repo}"
            );
        }
        assert!(
            is_repository(&"acme-org/repo.name_1".to_owned(), &())
                .err()
                .is_none()
        );
        assert!(
            is_branch_name(&"--upload-pack=evil".to_owned(), &())
                .err()
                .is_some()
        );
        assert!(
            is_branch_name(&"release/v1.0".to_owned(), &())
                .err()
                .is_none()
        );
    }
}
