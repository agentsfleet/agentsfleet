//! The deployment's page sizes: `[api]` in the daemon's file.
//!
//! Every list a handler serves reads its `?limit` bound from here, through
//! [`crate::services::Shared::pages`], rather than from a constant, and the
//! sentence a caller is refused with names the bound it missed.

use af_core::paging::{After, PagingRefusal, QUERY_LIMIT, QUERY_STARTING_AFTER, Walk};
use af_validate::{Ceiling, Limit};

use crate::handler::{Refusal, decoded_parameter, parameter};

/// The page sizes this deployment serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pages {
    /// Every keyset list: the most rows one page holds, and its default.
    pub list: Ceiling,
    /// A fleet's chat: the most messages one page holds, and its default.
    pub thread: Ceiling,
}

impl Default for Pages {
    fn default() -> Self {
        Self {
            list: af_core::paging::CEILING,
            thread: THREAD_CEILING,
        }
    }
}

/// A fleet's chat page when the deployment names none.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the thread page constants are small positive numbers"
)]
const THREAD_CEILING: Ceiling = Ceiling::new(
    afd_turns::view::THREAD_MAX_LIMIT as u32,
    afd_turns::view::THREAD_DEFAULT_LIMIT as u32,
);

/// `"{subject} between 1 and {max}"`: the sentence a page size outside
/// `ceiling` is refused with.
#[must_use]
pub fn limit_sentence(subject: &str, ceiling: Ceiling) -> String {
    format!("{subject} between 1 and {}", ceiling.max())
}

/// The refusal a list's paging earns: the limit's sentence names the
/// configured `ceiling`, and the sort and cursor sentences are the shared ones.
#[must_use]
pub fn refused(refusal: PagingRefusal, ceiling: Ceiling) -> Refusal {
    match refusal {
        PagingRefusal::Limit => {
            Refusal::malformed_sentence(limit_sentence("limit must be", ceiling))
        }
        other => Refusal::malformed(other.detail()),
    }
}

/// The page a query asks for: `?starting_after`, percent-decoded, and `?limit`
/// inside `ceiling`.
///
/// # Errors
/// `UZ-REQ-001` for a limit outside `ceiling`, or a cursor this daemon did not
/// issue for such a list.
pub fn walk(query: &str, ceiling: Ceiling) -> Result<Walk, Refusal> {
    let limit = Limit::parse(parameter(query, QUERY_LIMIT), ceiling)
        .map_err(|_break| refused(PagingRefusal::Limit, ceiling))?;
    let foreign = || refused(PagingRefusal::Cursor, ceiling);
    let after = decoded_parameter(query, QUERY_STARTING_AFTER)
        .map_err(|_broken| foreign())?
        .map(|raw| After::parse(&raw).map_err(|_unissued| foreign()))
        .transpose()?;
    Ok(Walk { after, limit })
}

#[cfg(test)]
mod tests {
    use af_core::paging::{PagingRefusal, Walk};
    use af_validate::Ceiling;

    /// A runner form-encodes the cursor and a browser escapes its colons; both
    /// read as the row the page before ended on.
    #[test]
    fn a_page_is_read_from_its_query_and_a_foreign_one_is_refused() {
        let ceiling = Ceiling::new(100, 50);
        let row = "0195b4ba-8d3a-7f13-8abc-2b3e1e0c1011";
        assert_eq!(super::walk("", ceiling).ok(), Some(Walk::first(50)));
        let query = format!("limit=2&starting_after=1970-01-01T00%3A00%3A02Z%3A{row}");
        let asked = super::walk(&query, ceiling).ok();
        assert_eq!(asked.as_ref().map(|walk| walk.limit), Some(2));
        assert_eq!(
            asked
                .and_then(|walk| walk.after)
                .map(|after| after.to_string()),
            Some(format!("1970-01-01T00:00:02Z:{row}"))
        );
        for refused in [
            "limit=0",
            "limit=101",
            "starting_after=%",
            "starting_after=x",
        ] {
            assert!(super::walk(refused, ceiling).is_err(), "{refused}");
        }
    }

    /// The limit sentence names the deployment's ceiling; sort and cursor
    /// refusals keep the shared sentences, whatever the ceiling.
    #[tokio::test]
    async fn each_paging_refusal_reads_as_its_own_sentence()
    -> Result<(), Box<dyn std::error::Error>> {
        for (refusal, detail) in [
            (PagingRefusal::Limit, "limit must be between 1 and 500"),
            (
                PagingRefusal::Sort,
                "sort must be one of the orderings this list offers",
            ),
            (
                PagingRefusal::Cursor,
                "starting_after must be a cursor issued under the same sort",
            ),
        ] {
            let response = axum::response::IntoResponse::into_response(super::refused(
                refusal,
                Ceiling::new(500, 50),
            ));
            assert_eq!(response.status(), http::StatusCode::BAD_REQUEST);
            let body: serde_json::Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), usize::MAX).await?,
            )?;
            assert_eq!(
                body.get("error_code").and_then(serde_json::Value::as_str),
                Some("UZ-REQ-001")
            );
            assert_eq!(
                body.get("detail").and_then(serde_json::Value::as_str),
                Some(detail)
            );
        }
        Ok(())
    }
}
