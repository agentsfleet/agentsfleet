//! Metadata-only API-key pages and in-memory sorting / cursor pagination.

use std::cmp::Ordering;

use af_core::paging::{Boundary, BoundaryKind, Cursor, Page, SortOrder as _};
use jiff::Timestamp;

use super::{ApiKeySort, KeyId};
use crate::{Result, error};

impl Boundary<ApiKeySort> for KeyRow {
    fn cursor(&self, sort: ApiKeySort) -> Cursor {
        match sort.boundary() {
            BoundaryKind::Timestamp => Cursor::Timestamp {
                at: self.created_at,
                id: self.id.clone(),
            },
            BoundaryKind::Text => Cursor::Text {
                value: self.name.clone(),
                id: self.id.clone(),
            },
        }
    }
}

/// One page of a user's provider-owned API keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listing {
    /// The keys on this page, in the requested order.
    pub keys: Vec<KeyRow>,
    /// Total keys owned by the caller across every page.
    pub total: i64,
}

impl Listing {
    /// Sorts `keys` by `page.sort`, seeks past `page.cursor`, and truncates to `page.limit`.
    ///
    /// # Errors
    /// [`crate::Error`] with `INVALID_REQUEST` when `page.cursor` carries a
    /// malformed key identifier or mismatches the requested sort boundary.
    pub fn paginate(mut keys: Vec<KeyRow>, page: &Page<ApiKeySort>) -> Result<Self> {
        let total = i64::try_from(keys.len()).unwrap_or(i64::MAX);
        keys.sort_by(|a, b| compare_rows(a, b, page.sort));

        let filtered: Vec<KeyRow> = match page.cursor.as_ref() {
            None => keys,
            Some(cursor) => {
                validate_cursor(cursor, page.sort)?;
                keys.into_iter()
                    .filter(|row| is_after_cursor(row, cursor, page.sort))
                    .collect()
            }
        };

        let limit = usize::try_from(page.limit).unwrap_or(0);
        let page_rows = filtered.into_iter().take(limit).collect();
        Ok(Self {
            keys: page_rows,
            total,
        })
    }
}

fn compare_rows(a: &KeyRow, b: &KeyRow, sort: ApiKeySort) -> Ordering {
    match sort {
        ApiKeySort::CreatedAscending => {
            (a.created_at, a.id.as_str()).cmp(&(b.created_at, b.id.as_str()))
        }
        ApiKeySort::CreatedDescending => {
            (b.created_at, b.id.as_str()).cmp(&(a.created_at, a.id.as_str()))
        }
        ApiKeySort::NameAscending => {
            (a.name.as_str(), a.id.as_str()).cmp(&(b.name.as_str(), b.id.as_str()))
        }
        ApiKeySort::NameDescending => {
            (b.name.as_str(), b.id.as_str()).cmp(&(a.name.as_str(), a.id.as_str()))
        }
    }
}

fn validate_cursor(cursor: &Cursor, sort: ApiKeySort) -> Result<()> {
    if cursor.kind() != sort.boundary() {
        return Err(error::cursor_invalid());
    }
    let id = match cursor {
        Cursor::Timestamp { id, .. } | Cursor::Text { id, .. } => id.as_str(),
    };
    KeyId::parse(id).map_err(|_invalid_id| error::cursor_invalid())?;
    Ok(())
}

fn is_after_cursor(row: &KeyRow, cursor: &Cursor, sort: ApiKeySort) -> bool {
    match (sort, cursor) {
        (ApiKeySort::CreatedAscending, Cursor::Timestamp { at, id }) => {
            (row.created_at, row.id.as_str()) > (*at, id.as_str())
        }
        (ApiKeySort::CreatedDescending, Cursor::Timestamp { at, id }) => {
            (row.created_at, row.id.as_str()) < (*at, id.as_str())
        }
        (ApiKeySort::NameAscending, Cursor::Text { value, id }) => {
            (row.name.as_str(), row.id.as_str()) > (value.as_str(), id.as_str())
        }
        (ApiKeySort::NameDescending, Cursor::Text { value, id }) => {
            (row.name.as_str(), row.id.as_str()) < (value.as_str(), id.as_str())
        }
        _ => false,
    }
}

/// One key, as a list shows it: metadata only, never a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRow {
    /// The provider's opaque key identifier (e.g. `ak_...`).
    pub id: String,
    /// Human-readable label.
    pub name: String,
    /// Optional recognition suffix when known.
    pub display_suffix: Option<String>,
    /// When it was created.
    pub created_at: Timestamp,
    /// When it was revoked, if revoked.
    pub revoked_at: Option<Timestamp>,
}

impl KeyRow {
    /// Whether it still authenticates: a key is live until revoked.
    #[must_use]
    pub const fn active(&self) -> bool {
        self.revoked_at.is_none()
    }
}
