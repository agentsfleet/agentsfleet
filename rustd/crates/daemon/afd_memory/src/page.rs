//! The shape of one operator page: which rows, and where it resumes.
//!
//! Store-agnostic values. How a store turns a view into a statement is the
//! store's business — see the Postgres store's `page` module.

use af_core::id::Uuid7;

use crate::error::detail::{LIST_FAILED, SEARCH_FAILED};

/// Which rows one page reads.
///
/// An enum rather than two optional parameters: a page has exactly ONE view.
/// The route settles the precedence — search beats category beats recent —
/// once, when it builds the variant, so the store has nothing left to get
/// wrong here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View<'a> {
    /// Everything the fleet remembers, newest first.
    Recent,
    /// One retention category of it.
    Category(&'a str),
    /// Entries whose key or content contains this text.
    Search(&'a str),
}

impl View<'_> {
    /// The sentence a refused statement on this view answers with.
    #[must_use]
    pub const fn detail(self) -> &'static str {
        match self {
            Self::Search(_text) => SEARCH_FAILED,
            Self::Recent | Self::Category(..) => LIST_FAILED,
        }
    }

    /// Whether an empty page from this view is a failed RECALL.
    ///
    /// Only a search is. A list or a category coming back empty means the
    /// fleet has learned nothing yet, or nothing under that label.
    #[must_use]
    pub const fn is_recall(self) -> bool {
        matches!(self, Self::Search(_text))
    }
}

/// Where a page resumes: the boundary row's `(created_at, key, fleet)`.
///
/// `created_at` and not `updated_at`: an upsert moves a row's `updated_at`
/// mid-walk, and a cursor over a column that moves under it skips or repeats.
/// The writer is part of the boundary because a page holding other fleets'
/// shared entries can hold two writers' rows under one key in one
/// millisecond; `(key, fleet)` is the table's unique pair, so the triple
/// names exactly one row and the seek skips neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct After<'a> {
    /// The boundary row's creation instant.
    pub created_at: jiff::Timestamp,
    /// Its key, which breaks a tie inside one millisecond.
    pub key: &'a str,
    /// Its writer, which breaks a tie between two fleets' entries under one
    /// key.
    pub fleet: &'a Uuid7,
}
