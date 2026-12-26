//! A list walked by an instant and the row's identifier: where a page starts,
//! what it holds, and where the next one goes on.
//!
//! The store takes a [`Walk`] and answers [`Walked`]; the HTTP plane reads the
//! first from `?starting_after&limit` and writes the second as `next_cursor`.

use std::fmt::{self, Display, Formatter};

use jiff::Timestamp;

use super::{Cursor, InvalidCursor};
use crate::id::Uuid7;

/// The row a page goes on after: its sort instant, and the identifier that
/// breaks a tie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct After {
    /// The row's sort instant.
    pub at: Timestamp,
    /// The row's identifier.
    pub id: Uuid7,
}

impl After {
    /// Reads the `starting_after` an earlier page's `next_cursor` named.
    ///
    /// # Errors
    /// Refuses anything this daemon did not issue for such a list.
    pub fn parse(raw: &str) -> Result<Self, InvalidCursor> {
        let Cursor::Timestamp { at, id } = Cursor::parse(raw)? else {
            return Err(InvalidCursor);
        };
        let id = Uuid7::parse(&id).map_err(|_not_a_row| InvalidCursor)?;
        Ok(Self { at, id })
    }
}

impl Display for After {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let (at, id) = (self.at, self.id.as_str().to_owned());
        Cursor::Timestamp { at, id }.fmt(f)
    }
}

/// One page asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Walk {
    /// Where the page goes on; `None` starts the list.
    pub after: Option<After>,
    /// The most rows it may hold.
    pub limit: u32,
}

impl Walk {
    /// The first page, of at most `limit` rows.
    #[must_use]
    pub const fn first(limit: u32) -> Self {
        Self { after: None, limit }
    }
}

/// One page read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Walked<T> {
    /// Its rows, in the list's order.
    pub rows: Vec<T>,
    /// Where the next page goes on; `None` when this one is the last.
    pub next: Option<After>,
}

impl<T> Walked<T> {
    /// The page `rows` holds, followed by another when `more`; `after` names
    /// the row the next page goes on after.
    pub fn new(rows: Vec<T>, more: bool, after: impl FnOnce(&T) -> After) -> Self {
        let next = rows.last().filter(|_last| more).map(after);
        Self { rows, next }
    }

    /// The page of at most `limit` rows in `fetched`, which was read one row
    /// further, so that whether another page follows is a fact.
    pub fn cut(mut fetched: Vec<T>, limit: u32, after: impl FnOnce(&T) -> After) -> Self {
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let more = fetched.len() > limit;
        fetched.truncate(limit);
        Self::new(fetched, more, after)
    }

    /// The `next_cursor` a caller sends back; `None` on the last page.
    #[must_use]
    pub fn next_cursor(&self) -> Option<String> {
        self.next.as_ref().map(ToString::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::{After, Walked};
    use crate::id::Uuid7;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const ROW: &str = "0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011";

    fn row(at: i64) -> Result<After, Box<dyn std::error::Error>> {
        Ok(After {
            at: jiff::Timestamp::from_second(at)?,
            id: Uuid7::parse(ROW)?,
        })
    }

    #[test]
    fn a_cursor_a_page_named_reads_back_as_its_last_row() -> TestResult {
        let rows = vec![row(1)?, row(2)?, row(3)?];

        let page = Walked::cut(rows, 2, Clone::clone);

        assert_eq!(page.rows, [row(1)?, row(2)?]);
        let cursor = page.next_cursor().ok_or("another page follows")?;
        assert_eq!(cursor, format!("1970-01-01T00:00:02Z:{ROW}"));
        assert_eq!(After::parse(&cursor).ok(), Some(row(2)?));
        Ok(())
    }

    #[test]
    fn a_last_page_names_no_cursor() -> TestResult {
        for held in [vec![], vec![row(1)?], vec![row(1)?, row(2)?]] {
            let count = held.len();
            let page = Walked::cut(held, 2, Clone::clone);
            assert_eq!((page.rows.len(), page.next), (count, None));
        }
        Ok(())
    }

    #[test]
    fn a_cursor_of_another_list_is_refused() {
        for foreign in [
            "",
            "page-2",
            "s:ZG9jcw:0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011",
            "1970-01-01T00:00:02Z:not-an-identifier",
        ] {
            assert!(After::parse(foreign).is_err(), "{foreign}");
        }
    }
}
