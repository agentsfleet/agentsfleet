//! The search function is built over the embedder's run-scoped service.
use super::*;
use guffbolt::tools::web::{SearchBackend, SearchResult};

#[derive(Debug)]
struct Pages(Result<Vec<SearchResult>, Refused>);

impl SearchBackend for Pages {
    fn search<'a>(
        &'a self,
        call: &'a CallRef,
        query: &'a str,
    ) -> OutboundFuture<'a, Vec<SearchResult>> {
        assert_eq!(call.call_id, "call-1");
        assert_eq!(query, "tides");
        Box::pin(std::future::ready(self.0.clone()))
    }

    fn extract<'a>(
        &'a self,
        _: &'a CallRef,
        url: &'a str,
    ) -> OutboundFuture<'a, (Response, Option<String>)> {
        assert_eq!(url, "https://docs.test/page");
        Box::pin(std::future::ready(Err(Refused::new(
            code::UPSTREAM_UNREACHABLE,
            "no pages",
        ))))
    }
}

#[tokio::test]
async fn a_web_search_answers_its_results_as_markdown() {
    let pages = Pages(Ok(vec![
        SearchResult {
            url: "https://test.example/a".into(),
            title: Some("Tides".into()),
            published: Some("2026-01-01".into()),
            excerpts: vec!["High at noon".into()],
        },
        SearchResult {
            url: "https://test.example/b".into(),
            title: None,
            published: None,
            excerpts: vec!["Low at six".into()],
        },
    ]));
    let tools = Tools::builder()
        .with_search(&pages)
        .build(&ToolsConfig::new(["web_search"]).expect("name"))
        .expect("search backend");
    let mut result = dispatch(&tools, "web_search", json!({"query":"tides"})).await;
    assert_eq!(result.error_code, None);
    assert_eq!(
        result.text,
        "## [Tides](https://test.example/a)\n\n2026-01-01\n\nHigh at noon\n\n## [https://test.example/b](https://test.example/b)\n\nLow at six"
    );
    let pages = result.take_sources();
    assert_eq!(
        pages
            .iter()
            .map(|source| source.url.as_str())
            .collect::<Vec<_>>(),
        ["https://test.example/a", "https://test.example/b"]
    );
    assert_eq!(result.sources(), []);
}

#[tokio::test]
async fn a_search_without_matches_succeeds_with_no_citations() {
    let pages = Pages(Ok(Vec::new()));
    let tools = Tools::builder()
        .with_search(&pages)
        .build(&ToolsConfig::new(["web_search"]).expect("name"))
        .expect("search backend");
    let result = dispatch(&tools, "web_search", json!({"query":"tides"})).await;
    assert_eq!(result.error_code, None);
    assert_eq!(result.text, "No results.");
    assert_eq!(result.sources(), []);
}

#[tokio::test]
async fn the_search_backend_failure_keeps_its_code_and_text() {
    let pages = Pages(Err(Refused::new(
        code::UPSTREAM_UNREACHABLE,
        "index unavailable",
    )));
    let tools = Tools::builder()
        .with_search(&pages)
        .build(&ToolsConfig::new(["web_search"]).expect("name"))
        .expect("search backend");

    let result = dispatch(&tools, "web_search", json!({"query":"tides"})).await;

    assert_eq!(result.error_code, Some(code::UPSTREAM_UNREACHABLE));
    assert_eq!(result.text, "[upstream_unreachable] index unavailable");
    assert_eq!(result.sources(), []);
}

#[tokio::test]
async fn a_failed_page_extraction_does_not_fall_back_to_an_outbound_request() {
    let pages = Pages(Ok(Vec::new()));
    let hook = Canned::ok(response(200, "direct request"));
    let tools = Tools::builder()
        .with_search(&pages)
        .with_outbound(&hook)
        .build(&ToolsConfig::new(["web_fetch"]).expect("name"))
        .expect("search backend and outbound hook");

    let result = dispatch(&tools, "web_fetch", json!({"url":"https://docs.test/page"})).await;

    assert_eq!(result.error_code, Some(code::UPSTREAM_UNREACHABLE));
    assert_eq!(result.text, "[upstream_unreachable] no pages");
    assert_eq!(result.sources(), []);
    assert_eq!(hook.sent(), []);
}
