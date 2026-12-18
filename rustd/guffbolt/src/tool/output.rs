//! What one call hands back to the loop: the text the model reads, why it
//! failed, and any media parts it read.

use std::fmt;

use guffbolt_ai::Media;

use crate::agents::Order;

/// What a call to a tool the loop does not hold reads, after its name.
const NOT_OFFERED: &str = "is not one of this run's tools";
/// What a call from a step cut at the output limit reads, after its name.
const CUT: &str = "was not run: the step reached the model's output limit and its \
                   arguments may be incomplete; call it again with shorter arguments";

/// Why a call failed, in the spelling the model reads.
///
/// An embedder keeps its own closed set of codes and converts each into this
/// one, so the harness can refuse a call in the same words without knowing
/// that set. Two codes are equal when they are spelled alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ErrorCode(&'static str);

impl ErrorCode {
    /// The model called a tool the loop does not hold.
    pub const NOT_OFFERED: Self = Self("tool_not_offered");
    /// The model's step stopped at its output limit, so the call may have
    /// been cut mid-argument and was not run.
    pub const OUTPUT_LIMIT_REACHED: Self = Self("output_limit_reached");
    /// What the call waited on ended before it answered.
    pub const INTERRUPTED: Self = Self("interrupted");
    /// The run already has as many children open, or started, as its caps
    /// allow, or its children are paused.
    pub const CHILD_CAP_REACHED: Self = Self("child_cap_reached");
    /// A child asked for a tool its parent does not hold.
    pub const CHILD_TOOL_NOT_HELD: Self = Self("child_tool_not_held");
    /// No child of the run has the id named.
    pub const CHILD_NOT_FOUND: Self = Self("child_not_found");
    /// Another call of the same step already asked the person a question.
    pub const QUESTION_PENDING: Self = Self("question_pending");

    /// The code spelled `spelling`.
    #[must_use]
    pub const fn new(spelling: &'static str) -> Self {
        Self(spelling)
    }

    /// The spelling the output text carries.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// A page a tool actually returned. The observer decides which fields it can disclose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The URL the tool read or returned in a search result.
    pub url: String,
    /// The title returned beside the URL, if any.
    pub title: Option<String>,
}

/// What one call hands back to the loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    /// What the model reads back.
    pub text: String,
    /// The process's exit code, for a call that ran one.
    pub exit_code: Option<i32>,
    /// Why the call failed, for one that did.
    pub error_code: Option<ErrorCode>,
    /// Media parts the call read, carried alongside its text output.
    pub media: Vec<Media>,
    /// The question a call asks the person: the loop ends
    /// [`crate::Ending::Waiting`] once the step's other calls ran, and the
    /// call's result is the answer the run is resumed with.
    pub asks: Option<String>,
    // Most calls return neither pages nor subagent work. Keep this result
    // small enough for tools to return their refusals by value.
    details: Option<Box<Details>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Details {
    sources: Vec<Source>,
    order: Option<Order>,
    yield_turn: bool,
}

impl ToolOutput {
    /// A call that succeeded with `text`.
    #[must_use]
    pub fn succeeded(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            exit_code: None,
            error_code: None,
            media: Vec::new(),
            asks: None,
            details: None,
        }
    }

    /// A call that failed: the model reads `[code] detail`, so the code
    /// reaches it with the reason rather than as a bare string.
    #[must_use]
    pub fn failed(code: impl Into<ErrorCode>, detail: &str) -> Self {
        let code = code.into();
        Self {
            text: format!("[{code}] {detail}"),
            exit_code: None,
            error_code: Some(code),
            media: Vec::new(),
            asks: None,
            details: None,
        }
    }

    /// A call that asks the person `question`: the model reads the answer,
    /// once the embedder resumes the run with it.
    #[must_use]
    pub fn asks(question: impl Into<String>) -> Self {
        let question = question.into();
        Self {
            text: question.clone(),
            exit_code: None,
            error_code: None,
            media: Vec::new(),
            asks: Some(question),
            details: None,
        }
    }

    /// A call that succeeded with `text` and yields the current turn to sleep
    /// until an external wake (such as an armed timer) starts the next turn.
    #[must_use]
    pub fn yield_turn(text: impl Into<String>) -> Self {
        Self {
            details: Some(Box::new(Details {
                sources: Vec::new(),
                order: None,
                yield_turn: true,
            })),
            ..Self::succeeded(text)
        }
    }

    /// A subagent call's answer: `order`, which the loop runs in the calling
    /// loop's place before the call ends, and whose answer the model reads.
    #[must_use]
    pub fn ordering(order: Order) -> Self {
        Self {
            details: Some(Box::new(Details {
                order: Some(order),
                sources: Vec::new(),
                yield_turn: false,
            })),
            ..Self::succeeded(String::new())
        }
    }

    /// A call to `name`, which the loop holds no tool for. The model reads
    /// it as a tool error and the next step still runs.
    #[must_use]
    pub fn not_offered(name: &str) -> Self {
        Self::failed(ErrorCode::NOT_OFFERED, &format!("{name} {NOT_OFFERED}"))
    }

    /// A call to `name` from a step the provider cut at its output limit:
    /// its arguments may be incomplete, so it is never run.
    #[must_use]
    pub fn cut(name: &str) -> Self {
        Self::failed(ErrorCode::OUTPUT_LIMIT_REACHED, &format!("{name} {CUT}"))
    }

    /// Attach pages obtained by this call to its observed completion.
    #[must_use]
    pub fn with_sources(mut self, sources: Vec<Source>) -> Self {
        if sources.is_empty() {
            drop(self.take_sources());
        } else {
            self.details.get_or_insert_default().sources = sources;
        }
        self
    }

    /// Pages returned by the tool, in their original order.
    #[must_use]
    pub fn sources(&self) -> &[Source] {
        self.details
            .as_deref()
            .map_or(&[], |details| details.sources.as_slice())
    }

    /// Transfer the page results to the observer without cloning their strings.
    #[must_use]
    pub fn take_sources(&mut self) -> Vec<Source> {
        let Some(details) = self.details.as_mut() else {
            return Vec::new();
        };
        let sources = std::mem::take(&mut details.sources);
        if details.order.is_none() && !details.yield_turn {
            self.details = None;
        }
        sources
    }

    /// Whether this call asks the loop to settle the turn as [`crate::Ending::Sleeping`].
    #[must_use]
    pub fn yields_turn(&self) -> bool {
        self.details
            .as_deref()
            .is_some_and(|details| details.yield_turn)
    }

    pub(crate) fn take_order(&mut self) -> Option<Order> {
        self.details.as_mut()?.order.take()
    }

    /// The same output, with `media` appended to its attached parts.
    #[must_use]
    pub fn with_media(mut self, media: Media) -> Self {
        self.media.push(media);
        self
    }
}
