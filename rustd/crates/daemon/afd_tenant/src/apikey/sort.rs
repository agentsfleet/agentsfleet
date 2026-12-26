//! The orderings the api-key list offers, as a closed vocabulary.
//!
//! # Why the vocabulary lives beside the statement
//!
//! An ORDER BY clause cannot be a bind parameter, so it is interpolated — and
//! the only thing that makes that safe is that the clause comes from a value
//! nothing but [`ApiKeySort::parse`] can produce. Keeping the enum in the crate
//! that owns the statement means the clause and the columns it names are read
//! together; keeping it out of the HTTP layer means no handler is in a position
//! to assemble one.

use af_core::paging::{BoundaryKind, SortOrder};

/// How a tenant's api-keys are ordered.
///
/// Four orderings, matching `sortSpecFor`'s allowlist exactly — the dashboard
/// sends these spellings, so they are wire values rather than a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiKeySort {
    /// Oldest first.
    CreatedAscending,
    /// Newest first — what a caller naming nothing gets.
    CreatedDescending,
    /// By name, A to Z.
    NameAscending,
    /// By name, Z to A.
    NameDescending,
}

impl SortOrder for ApiKeySort {
    /// Newest first. A key list is read to find the one just minted far more
    /// often than to audit the oldest.
    const DEFAULT: Self = Self::CreatedDescending;

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "created_at" => Some(Self::CreatedAscending),
            "-created_at" => Some(Self::CreatedDescending),
            "key_name" => Some(Self::NameAscending),
            "-key_name" => Some(Self::NameDescending),
            _ => None,
        }
    }

    fn boundary(self) -> BoundaryKind {
        match self {
            Self::CreatedAscending | Self::CreatedDescending => BoundaryKind::Timestamp,
            Self::NameAscending | Self::NameDescending => BoundaryKind::Text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allowlist_is_the_four_spellings_the_dashboard_sends() {
        let accepted = [
            ("created_at", ApiKeySort::CreatedAscending),
            ("-created_at", ApiKeySort::CreatedDescending),
            ("key_name", ApiKeySort::NameAscending),
            ("-key_name", ApiKeySort::NameDescending),
        ];
        for (raw, expected) in accepted {
            assert_eq!(ApiKeySort::parse(raw), Some(expected), "sort {raw:?}");
        }
        for raw in ["id", "-id", "key_hash", "created_at ASC", "", "CREATED_AT"] {
            assert_eq!(ApiKeySort::parse(raw), None, "sort {raw:?}");
        }
    }

    #[test]
    fn a_boundary_kind_follows_the_column_the_sort_names() {
        for sort in [ApiKeySort::CreatedAscending, ApiKeySort::CreatedDescending] {
            assert_eq!(sort.boundary(), BoundaryKind::Timestamp);
        }
        for sort in [ApiKeySort::NameAscending, ApiKeySort::NameDescending] {
            assert_eq!(sort.boundary(), BoundaryKind::Text);
        }
    }
}
