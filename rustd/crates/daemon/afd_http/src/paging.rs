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
    use http::StatusCode;

    use crate::handler::Refusal;

    type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// The status, the code and the sentence a caller reads.
    type Told = (StatusCode, Option<String>, Option<String>);

    async fn told(refused: Refusal) -> Outcome<Told> {
        let response = axum::response::IntoResponse::into_response(refused);
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await?;
        let body: serde_json::Value = serde_json::from_slice(&body)?;
        let field = |name| Some(body.get(name)?.as_str()?.to_owned());
        Ok((status, field("error_code"), field("detail")))
    }

    fn refusal(detail: &str) -> Told {
        let code = Some("UZ-REQ-001".to_owned());
        (StatusCode::BAD_REQUEST, code, Some(detail.to_owned()))
    }

    /// A runner form-encodes the cursor and a browser escapes its colons; both
    /// read as the row the page before ended on.
    #[tokio::test]
    async fn a_page_is_read_from_its_query_and_a_foreign_one_is_refused() -> Outcome {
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
        let limit = "limit must be between 1 and 100";
        let cursor = "starting_after must be a cursor issued under the same sort";
        for (query, detail) in [
            ("limit=0", limit),
            ("limit=101", limit),
            ("starting_after=%", cursor),
            ("starting_after=x", cursor),
        ] {
            let refused = super::walk(query, ceiling).err().ok_or(query)?;
            assert_eq!(told(refused).await?, refusal(detail), "{query}");
        }
        Ok(())
    }

    /// The limit sentence names the deployment's ceiling; sort and cursor
    /// refusals keep the shared sentences, whatever the ceiling.
    #[tokio::test]
    async fn each_paging_refusal_reads_as_its_own_sentence() -> Outcome {
        for (paging, detail) in [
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
            let refused = super::refused(paging, Ceiling::new(500, 50));
            assert_eq!(told(refused).await?, refusal(detail));
        }
        Ok(())
    }
}
