//! Typed browser actions and their replies.

use std::fmt;
use std::pin::Pin;

use bytes::Bytes;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::tool::{Source, ToolOutput};
use crate::tools::files::image;
use crate::tools::{Context, Handler, Limits, NoArguments, Refusal};

/// One browser operation, with a refusal it can explain to the model.
pub type BrowserFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, Refusal>> + Send + 'a>>;

/// One run's browser, shared by its tools.
pub trait Browser: Send + Sync + fmt::Debug {
    /// Opens an address and returns a fresh snapshot.
    fn open<'a>(&'a self, url: &'a str) -> BrowserFuture<'a, Snapshot>;

    /// Acts on the open page and returns its snapshot.
    fn act(&self, action: Action) -> BrowserFuture<'_, Snapshot>;

    /// Captures a PNG of the open page.
    fn screenshot(&self) -> BrowserFuture<'_, Bytes>;
}

/// The page text the model reads and the source its tool result can cite.
#[derive(Debug)]
pub struct Snapshot {
    /// The title, URL and visible nodes, including actionable references.
    pub text: String,
    /// The page the tool actually visited.
    pub source: Source,
}

impl From<Snapshot> for ToolOutput {
    fn from(snapshot: Snapshot) -> Self {
        Self::succeeded(snapshot.text).with_sources(vec![snapshot.source])
    }
}

/// Opens a page by its address.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Open {
    /// The absolute HTTPS URL to open.
    url: String,
}

/// An action the model can ask the browser to take.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    /// Reads the current page again.
    Read {
        /// Returns only nodes whose text matches this string, when given.
        find: Option<String>,
    },
    /// Clicks an element in the current snapshot.
    Click {
        /// The element reference from the current snapshot.
        target: String,
    },
    /// Types into an element in the current snapshot.
    Type {
        /// The element reference from the current snapshot.
        target: String,
        /// The text to type.
        text: String,
        /// Press Enter after typing.
        #[serde(default)]
        submit: bool,
    },
    /// Scrolls one viewport.
    Scroll {
        /// The direction to scroll.
        direction: Direction,
    },
    /// Goes back one page.
    Back,
}

/// The direction to scroll the page.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Toward the top of the page.
    Up,
    /// Toward the bottom of the page.
    Down,
}

backed! {
    /// Opens a page in the browser.
    BrowserOpen over Browser
}

impl Handler for BrowserOpen<'_> {
    const NAME: &'static str = "browser_open";
    const DESCRIPTION: &'static str =
        "Open an HTTPS page and read its title, text and actionable element references.";
    type Arguments = Open;

    async fn run(&self, arguments: Open, _context: Context<'_>) -> ToolOutput {
        self.backend
            .open(&arguments.url)
            .await
            .map_or_else(ToolOutput::from, ToolOutput::from)
    }
}

backed! {
    /// Drives the open page.
    Browse over Browser
}

impl Handler for Browse<'_> {
    const NAME: &'static str = "browser";
    const DESCRIPTION: &'static str = "Read, scroll, go back, click or type on the open page. Use element references from the latest snapshot for clicks and typing.";
    type Arguments = Action;

    async fn run(&self, arguments: Action, _context: Context<'_>) -> ToolOutput {
        self.backend
            .act(arguments)
            .await
            .map_or_else(ToolOutput::from, ToolOutput::from)
    }
}

/// Captures the open page for a wire that can carry an image.
#[derive(Debug, Clone, Copy)]
pub struct Screenshot<'run> {
    browser: &'run dyn Browser,
    image_input: bool,
    limits: Limits,
}

impl<'run> Screenshot<'run> {
    /// A screenshot over `browser`, held to the image limits of this run.
    #[must_use]
    pub const fn new(browser: &'run dyn Browser, image_input: bool, limits: Limits) -> Self {
        Self {
            browser,
            image_input,
            limits,
        }
    }
}

impl Handler for Screenshot<'_> {
    const NAME: &'static str = "screenshot";
    const DESCRIPTION: &'static str = "Capture the open page as an image. Use it when you need information the text snapshot cannot show.";
    type Arguments = NoArguments;

    async fn run(&self, _arguments: NoArguments, _context: Context<'_>) -> ToolOutput {
        if !self.image_input {
            return image::no_image_input();
        }
        let bytes = match self.browser.screenshot().await {
            Ok(bytes) => bytes,
            Err(refusal) => return refusal.into(),
        };
        match image::screenshot_image(bytes, self.limits) {
            Ok(media) => {
                let bytes = media.data.len();
                ToolOutput::succeeded(format!(
                    "Attached a screenshot ({bytes} bytes, image/png). This image is held in memory (not written to disk); do not write it with file_write."
                ))
                .with_media(media)
            }
            Err(refusal) => refusal,
        }
    }
}
