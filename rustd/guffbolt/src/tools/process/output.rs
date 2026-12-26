//! What a process said, as the model reads it: output in the order it
//! arrived, cut in the middle to a budget, and a status line last.
//!
//! What a call has not read yet is kept as a head and a tail
//! (the environment's edges), and a call reads only once it is done waiting,
//! so it holds those edges at most, whatever the process said meanwhile; the
//! next call starts from where this one stopped. This budget is the model's,
//! and smaller. Output that fits it carries a marker where each gap fell;
//! output that does not carries one marker counting every byte not shown. A
//! process whose output was still open when it ended says so before its
//! status. The status line comes last so the thread's `output_head`
//! stays the command's own first lines, and it is worded as models are
//! trained to read it.

use std::borrow::Cow;

use tokio::time::Instant;

use crate::tool::ErrorCode;
use crate::tools::code;
use crate::tools::env::{Ending, Process, ProcessEvent};

/// The bytes one token is taken to cover.
const BYTES_PER_TOKEN: usize = 4;
/// The tokens of output a call reads back when the model names no budget.
const OUTPUT_TOKENS_DEFAULT: usize = 10_000;
/// The default tool output budget, in bytes: what a command, a process check, a
/// process notice, an HTTP reply and a web page each read back at most.
// limit: TL06
pub const DEFAULT_BYTES: usize = OUTPUT_TOKENS_DEFAULT * BYTES_PER_TOKEN;
/// How a process that exited reads.
const EXITED: &str = "Process exited with code";
/// How a process a signal ended reads.
const SIGNALED: &str = "Process killed by signal";
/// How a process the environment killed at its timeout reads.
pub const TIMED_OUT: &str = "Process timed out";
/// How a process the kernel killed for its environment's memory reads.
const OUT_OF_MEMORY: &str = "Process killed: out of memory";
/// How a process whose ending never reached the caller reads.
const INTERRUPTED: &str = "Process interrupted before its ending arrived";
/// What a call whose process ended with its output still open reads last:
/// nothing written after the drain gave it up is shown.
const ABANDONED: &str =
    "... the process ended with its output still open; what was written after is not shown ...";

/// A process's output as it arrived, whichever stream carried it, and the
/// bytes dropped unread between its head and tail.
#[derive(Debug, Default)]
pub struct Collected {
    bytes: Vec<u8>,
    /// Where in `bytes` each gap fell, and the bytes it dropped.
    gaps: Vec<(usize, u64)>,
    /// Whether output still arriving when the process ended was left behind.
    abandoned: bool,
}

impl Collected {
    /// Waits until `process` ends or `deadline` passes, then reads what
    /// arrived; `None` while it still runs.
    pub async fn until(&mut self, process: &mut Process, deadline: Instant) -> Option<Ending> {
        let _still_running = tokio::time::timeout_at(deadline, process.events.finished()).await;
        self.arrived(process)
    }

    /// Takes what already arrived, without waiting: the ending when it was
    /// among it, and `Interrupted` for events that finished with none.
    pub fn arrived(&mut self, process: &mut Process) -> Option<Ending> {
        let (events, finished) = process.events.take_ready();
        for event in events {
            if let Some(ending) = self.take(event) {
                return Some(ending);
            }
        }
        finished.then_some(Ending::Interrupted)
    }

    /// Keeps one event; the ending when it was the last.
    fn take(&mut self, event: ProcessEvent) -> Option<Ending> {
        match event {
            ProcessEvent::Output { data, .. } => {
                self.bytes.extend_from_slice(&data);
                None
            }
            ProcessEvent::Omitted { bytes } => {
                self.gaps.push((self.bytes.len(), bytes));
                None
            }
            ProcessEvent::Ended {
                ending,
                output_abandoned,
            } => {
                self.abandoned = output_abandoned;
                Some(ending)
            }
        }
    }

    /// Raw bytes collected so far.
    #[must_use]
    pub(super) fn raw_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The output as text, at most `budget` bytes of it. What fits is shown
    /// whole, a marker where each gap fell; what does not is its first and
    /// last halves around one marker counting every byte not shown. Output
    /// left behind at the process's end is said last.
    #[must_use]
    pub fn text(&self, budget: usize) -> String {
        let whole = String::from_utf8_lossy(&self.bytes);
        let shown = if whole.len() > budget {
            self.cut(&whole, budget)
        } else if self.gaps.is_empty() {
            whole.into_owned()
        } else {
            self.with_gaps()
        };
        if self.abandoned {
            with_line(shown, ABANDONED)
        } else {
            shown
        }
    }

    /// The whole output, a marker on a line of its own where each gap fell.
    fn with_gaps(&self) -> String {
        let mut shown = String::new();
        let mut from = 0;
        for (at, bytes) in &self.gaps {
            let run = self.bytes.get(from..*at).unwrap_or_default();
            shown.push_str(&String::from_utf8_lossy(run));
            shown = with_line(shown, &marker(*bytes));
            shown.push('\n');
            from = *at;
        }
        let rest = self.bytes.get(from..).unwrap_or_default();
        shown.push_str(&String::from_utf8_lossy(rest));
        shown
    }

    /// The first and last halves of `whole` around one marker, which counts
    /// the bytes cut between them and every gap.
    fn cut(&self, whole: &str, budget: usize) -> String {
        let unread = self
            .gaps
            .iter()
            .fold(0_u64, |sum, (_at, bytes)| sum.saturating_add(*bytes));
        around_marker(whole, budget, unread)
    }
}

/// `text` as the model reads it, at most `budget` bytes of it: whole when it
/// fits, else its first and last halves around one marker that counts what is
/// not shown.
#[must_use]
pub fn shortened(text: &str, budget: usize) -> Cow<'_, str> {
    if text.len() <= budget {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(around_marker(text, budget, 0))
    }
}

/// The first and last halves of `whole` around one marker, which counts the
/// bytes cut between them and `unread` more.
fn around_marker(whole: &str, budget: usize, unread: u64) -> String {
    let (head, tail) = edges(whole, budget);
    let cut = u64::try_from(whole.len() - head.len() - tail.len()).unwrap_or(u64::MAX);
    let marked = with_line(head.to_owned(), &marker(cut.saturating_add(unread)));
    if tail.is_empty() {
        marked
    } else {
        format!("{marked}\n{tail}")
    }
}

/// How `omitted` bytes not shown read.
fn marker(omitted: u64) -> String {
    format!("... {omitted} bytes omitted ...")
}

/// `text`'s first and last halves of `budget` bytes, cut on character
/// boundaries: all of it, and no tail, when it fits.
fn edges(text: &str, budget: usize) -> (&str, &str) {
    if text.len() <= budget {
        return (text, "");
    }
    let half = budget.div_euclid(2);
    let head_end = text.floor_char_boundary(half);
    let tail_start = text.ceil_char_boundary(text.len() - (budget - half));
    (
        text.get(..head_end).unwrap_or_default(),
        text.get(tail_start..).unwrap_or_default(),
    )
}

/// `text` with `line` after it, on a line of its own.
#[must_use]
pub fn with_line(mut text: String, line: &str) -> String {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(line);
    text
}

/// The bytes a call reads back for `tokens` tokens, or for the default when
/// the model names none.
///
/// Never more tokens than the two edges of `edge_bytes` a call can hold, at
/// four bytes a token, whatever the model asks.
#[must_use]
pub fn budget(tokens: Option<usize>, edge_bytes: usize) -> usize {
    let most = edge_bytes.saturating_mul(2).div_euclid(BYTES_PER_TOKEN);
    tokens
        .unwrap_or(OUTPUT_TOKENS_DEFAULT)
        .min(most)
        .saturating_mul(BYTES_PER_TOKEN)
}

/// How a process that ended as `ending` reads.
#[must_use]
pub fn status(ending: Ending) -> String {
    match ending {
        Ending::Exited(code) => format!("{EXITED} {code}"),
        Ending::Signaled(signal) => format!("{SIGNALED} {signal}"),
        Ending::TimedOut => TIMED_OUT.to_owned(),
        Ending::OutOfMemory => OUT_OF_MEMORY.to_owned(),
        Ending::Interrupted => INTERRUPTED.to_owned(),
    }
}

/// The code a call fails with when its process did not end by itself.
#[must_use]
pub const fn error_code(ending: Ending) -> Option<ErrorCode> {
    match ending {
        Ending::TimedOut => Some(code::TIMED_OUT),
        Ending::OutOfMemory => Some(code::OUT_OF_MEMORY),
        Ending::Interrupted => Some(ErrorCode::INTERRUPTED),
        Ending::Exited(_) | Ending::Signaled(_) => None,
    }
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
