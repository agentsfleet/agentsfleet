//! The browser tools over the run's own browser.

use std::future::ready;
use std::io::Cursor;

use guffbolt::Source;
use guffbolt::tools::browser::{Action, Browser, BrowserFuture, Snapshot};
use guffbolt::tools::{Backend, Limits, Refusal};
use image::{ColorType, ImageEncoder};

use super::*;

#[derive(Debug, Default)]
struct FakeBrowser {
    opened: Mutex<Vec<String>>,
    actions: AtomicU64,
    captures: AtomicU64,
    closed: bool,
}

impl Browser for FakeBrowser {
    fn open<'a>(&'a self, url: &'a str) -> BrowserFuture<'a, Snapshot> {
        lock(&self.opened).push(url.to_owned());
        Box::pin(ready(Ok(Snapshot {
            text: "Example Domain\ne1 link Read more".to_owned(),
            source: Source {
                url: url.to_owned(),
                title: Some("Example Domain".to_owned()),
            },
        })))
    }

    fn act(&self, _action: Action) -> BrowserFuture<'_, Snapshot> {
        self.actions.fetch_add(1, Ordering::Relaxed);
        Box::pin(ready(Err(Refusal::new(
            code::BROWSER_UNAVAILABLE,
            "the page closed",
        ))))
    }

    fn screenshot(&self) -> BrowserFuture<'_, Bytes> {
        self.captures.fetch_add(1, Ordering::Relaxed);
        let result = if self.closed {
            Err(Refusal::new(code::BROWSER_UNAVAILABLE, "no page is open"))
        } else {
            let mut png = Vec::new();
            image::codecs::png::PngEncoder::new(Cursor::new(&mut png))
                .write_image(&[0; 12_000], 4000, 1, ColorType::Rgb8.into())
                .expect("fixture PNG");
            Ok(Bytes::from(png))
        };
        Box::pin(ready(result))
    }
}

fn tools(browser: &dyn Browser, image_input: bool) -> Tools<ContextTool<'_>> {
    let config = ToolsConfig::new(["browser_open", "browser", "screenshot"]).expect("three names");
    Tools::builder()
        .with_browser(browser)
        .with_image_input(image_input)
        .build(&config)
        .expect("a browser is given")
}

#[test]
fn the_builder_requires_a_browser_for_page_tools() {
    let refused = Tools::builder()
        .with_env(&FakeEnv::default())
        .build(&ToolsConfig::new(["browser_open"]).expect("one name"))
        .expect_err("missing browser");
    assert_eq!(refused.backend(), Some(Backend::Browser));
    assert_eq!(refused.tool(), "browser_open");
    assert_eq!(
        refused.to_string(),
        "browser_open needs a browser backend, and the builder was given none"
    );
}

#[tokio::test]
async fn a_malformed_browser_action_is_refused_naming_the_field() {
    let browser = FakeBrowser::default();
    let tools = tools(&browser, true);
    for (args, field) in [
        (json!({"action": "hover"}), "hover"),
        (json!({"action": "click"}), "target"),
        (json!({"action": "read", "unknown": true}), "unknown"),
    ] {
        let output = dispatch(&tools, "browser", args).await;
        assert_eq!(output.error_code, Some(code::INVALID_ARGUMENTS));
        assert!(output.text.contains(field), "{}", output.text);
    }
    assert_eq!(browser.actions.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn the_browser_tools_return_the_snapshot_and_page_source() {
    let browser = FakeBrowser::default();
    let tools = tools(&browser, true);
    let url = "https://example.com";
    let opened = dispatch(&tools, "browser_open", json!({"url": url})).await;
    assert_eq!(opened.error_code, None);
    assert_eq!(opened.text, "Example Domain\ne1 link Read more");
    assert_eq!(
        opened.sources(),
        &[Source {
            url: url.to_owned(),
            title: Some("Example Domain".to_owned()),
        }]
    );
    assert_eq!(lock(&browser.opened).as_slice(), [url]);

    let acted = dispatch(
        &tools,
        "browser",
        json!({"action": "click", "target": "e1"}),
    )
    .await;
    assert_eq!(acted.error_code, Some(code::BROWSER_UNAVAILABLE));
    assert_eq!(acted.text, "[browser_unavailable] the page closed");
}

#[tokio::test]
async fn a_screenshot_takes_the_image_gate() {
    let browser = FakeBrowser::default();
    let refused = dispatch(&tools(&browser, false), "screenshot", json!({})).await;
    assert_eq!(refused.error_code, Some(code::IMAGE_INPUT_UNAVAILABLE));
    assert_eq!(refused.media, []);
    assert_eq!(browser.captures.load(Ordering::Relaxed), 0);

    let shown = dispatch(&tools(&browser, true), "screenshot", json!({})).await;
    assert_eq!(shown.error_code, None);
    assert!(shown.text.starts_with("Attached a screenshot ("));
    assert!(shown.text.contains("held in memory"));
    assert!(shown.text.contains("not written to disk"));
    assert_eq!(shown.media.len(), 1);
    let picture = shown.media.first().expect("a fitted image");
    assert_eq!(picture.media_type, guffbolt::MediaType::Png);
    let decoded = image::load_from_memory(&picture.data).expect("valid PNG");
    assert_eq!((decoded.width(), decoded.height()), (2048, 1));
    assert_eq!(browser.captures.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn a_screenshot_the_browser_cannot_take_fails_without_an_image() {
    let browser = FakeBrowser {
        closed: true,
        ..Default::default()
    };
    let shot = dispatch(&tools(&browser, true), "screenshot", json!({})).await;
    assert_eq!(shot.error_code, Some(code::BROWSER_UNAVAILABLE));
    assert_eq!(shot.text, "[browser_unavailable] no page is open");
    assert_eq!(shot.media, []);
}

#[tokio::test]
async fn a_screenshot_above_the_image_budget_returns_no_attachment() {
    let browser = FakeBrowser::default();
    let config = ToolsConfig::new(["screenshot"]).expect("one name");
    let tools = Tools::builder()
        .with_browser(&browser)
        .with_image_input(true)
        .with_limits(Limits {
            max_image_bytes: 1,
            ..Limits::DEFAULT
        })
        .build(&config)
        .expect("the browser is given");
    let shot = dispatch(&tools, "screenshot", json!({})).await;
    assert_eq!(shot.error_code, Some(code::FILE_TOO_LARGE));
    assert!(shot.text.contains("The fitted screenshot exceeds 1 bytes"));
    assert_eq!(shot.media, []);
    assert_eq!(browser.captures.load(Ordering::Relaxed), 1);
}
