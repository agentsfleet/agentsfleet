#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use af_core::test_util::trace::Capture;
use serde_json::json;

use super::EVENT_REFUSED;
use crate::catalog::{BROWSER, BROWSER_OPEN, FILE_READ, SCREENSHOT};
use crate::run::Run;
use crate::runtime::ToolErrorCode;
use crate::sandbox::ScriptedGuest;
use crate::testing::{Live, call, call_in, hosted, offered};

/// The argument name a file call spells.
const PATH: &str = "path";
/// A file the run's other tools still reach.
const PAGE: &str = "page.txt";
const STILL_HERE: &str = "still here";

/// The tools the refusal log names, in order; every entry names its run.
fn refused_tools_logged(capture: &Capture) -> Vec<String> {
    let refusals: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some(EVENT_REFUSED))
        .collect();
    assert!(
        refusals.iter().all(|event| event.field("run_id").is_some()),
        "{refusals:?}"
    );
    refusals
        .iter()
        .filter_map(|event| event.field("tool").map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn a_browser_that_cannot_answer_says_why() {
    let capture = Capture::install();
    let scripted = ScriptedGuest::default();
    let live = Live::start().await;
    std::fs::write(live.root.join(PAGE), STILL_HERE).unwrap();
    let (catalog, _sent) = hosted();
    let selection = catalog
        .select(&[
            BROWSER_OPEN.name(),
            BROWSER.name(),
            SCREENSHOT.name(),
            FILE_READ.name(),
        ])
        .unwrap();
    let run = Run::default().with_image_input(true);

    let mut refusals = Vec::with_capacity(3);
    for (entry, arguments) in [
        (&BROWSER_OPEN, json!({"url": "https://example.com"})),
        (&BROWSER, json!({"action": "click", "target": "e1"})),
        (&SCREENSHOT, json!({})),
    ] {
        let tool = offered(&selection, entry);
        refusals.push((
            entry.name(),
            call_in(tool, &scripted, &run, arguments).await,
        ));
    }
    let read = call_in(
        offered(&selection, &FILE_READ),
        &live.client,
        &run,
        json!({PATH: PAGE}),
    )
    .await;

    for (name, refused) in &refusals {
        assert_eq!(
            refused.error_code,
            Some(ToolErrorCode::BrowserUnavailable.into()),
            "{name}: {refused:?}"
        );
        assert_eq!(
            refused.text,
            "[browser_unavailable] This sandbox engine supplies no browser."
        );
    }
    assert!(scripted.spawned().is_empty(), "no process was started");
    assert_eq!(read.text, STILL_HERE, "the run's other tools still run");
    assert_eq!(
        refused_tools_logged(&capture),
        ["browser_open", "browser", "screenshot"]
    );
    live.stop().await;
}

/// Invalid arguments are caught before execution even if a browser is absent.
#[tokio::test]
async fn malformed_arguments_do_not_reach_the_browser() {
    let (catalog, _sent) = hosted();
    let selection = catalog.select(&[BROWSER.name()]).unwrap();
    let run = Run::default();

    for arguments in [
        json!(null),
        json!("click"),
        json!([1, 2]),
        json!({"nested": {"deep": true}}),
    ] {
        let refused = call(offered(&selection, &BROWSER), &run, arguments).await;

        assert_eq!(
            refused.error_code,
            Some(ToolErrorCode::InvalidArguments.into()),
            "{refused:?}"
        );
    }
}
