//! What the built-in tools hold a run to, chosen by the embedder when it
//! builds them ([`ToolsBuilder::with_limits`](super::ToolsBuilder::with_limits)).
//!
//! Every default is the value the tool ran with before the embedder could
//! choose: a builder given no limits builds the tools it always built. Each
//! value lives here and nowhere else; a tool reads the limit it was built
//! with, and so does what the model is told about it.

use std::time::Duration;

/// The bounds the built-in tools apply to a run's calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How long `shell` and `git` run a command when the model names no
    /// timeout.
    pub default_timeout: Duration,
    /// The shortest `exec_command` and `write_stdin` wait for output.
    pub min_yield: Duration,
    /// The longest `exec_command` and `write_stdin` wait for output; at
    /// least `min_yield`.
    pub max_yield: Duration,
    /// How long `exec_command` and `write_stdin` wait when the model names no
    /// yield.
    pub default_yield: Duration,
    /// The shortest an empty `write_stdin` waits for output.
    pub min_empty_stdin_yield: Duration,
    /// Most recently used shell sessions protected from LRU eviction.
    pub protected_sessions: usize,
    /// Default command output budget in bytes when the model names none.
    pub default_output_bytes: usize,
    /// Hard output ceiling in bytes for `web_fetch`.
    pub web_fetch_max_bytes: usize,
    /// Lines `file_read` returns when the model names no limit.
    pub default_read_lines: usize,
    /// Default match cap for `grep`.
    pub default_grep_matches: usize,
    /// Default display character cap per matching line in `grep`.
    pub default_grep_line_chars: usize,
    /// Default entry cap for `ls`.
    pub default_ls_entries: usize,
    /// Default path cap for `find`.
    pub default_find_entries: usize,
    /// The longer side `image` scales a larger picture down to, in pixels.
    pub max_image_dimension: u32,
    /// The largest picture `image` shows the model, after scaling, in bytes.
    pub max_image_bytes: u64,
    /// The longest `sleep` waits.
    pub max_sleep: Duration,
    /// How long `wait_agent` waits when the model names no timeout.
    pub default_wait: Duration,
    /// The longest `wait_agent` waits for a child.
    pub max_wait: Duration,
    /// Timeout for MCP server tool/resource calls.
    pub mcp_call_timeout: Duration,
}

impl Limits {
    /// The bounds the tools held before an embedder could choose them.
    pub const DEFAULT: Self = Self {
        default_timeout: Duration::from_secs(10),
        min_yield: Duration::from_millis(250),
        max_yield: Duration::from_secs(30),
        default_yield: super::process::exec_session::YIELD_DEFAULT,
        min_empty_stdin_yield: super::process::exec_session::EMPTY_WRITE_YIELD_MIN,
        protected_sessions: super::process::sessions::SESSIONS_PROTECTED,
        default_output_bytes: super::process::output::DEFAULT_BYTES,
        web_fetch_max_bytes: super::process::output::DEFAULT_BYTES,
        default_read_lines: 2000,
        default_grep_matches: 100,
        default_grep_line_chars: 500,
        default_ls_entries: 500,
        default_find_entries: 1000,
        // The longest side the image wires take without scaling it again.
        max_image_dimension: 2048,
        // The Messages wire's cap per image, the stricter of the two wires
        // that take one.
        max_image_bytes: 5 * 1024 * 1024,
        max_sleep: Duration::from_hours(12),
        default_wait: super::agents::WAIT_DEFAULT,
        // Zero is allowed, to only look.
        max_wait: Duration::from_hours(1),
        mcp_call_timeout: super::mcp::CALL_TIMEOUT,
    };
}

impl Default for Limits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// `span` as the model reads it: its milliseconds, and the largest whole
/// hours, minutes or seconds it is, when it is one.
pub(crate) fn spoken(span: Duration) -> String {
    let ms = super::process::saturating_millis(span);
    [(3_600_000, "hour"), (60_000, "minute"), (1_000, "second")]
        .into_iter()
        .find(|&(unit, _)| ms >= unit && ms.is_multiple_of(unit))
        .map_or_else(
            || format!("{ms} milliseconds"),
            |(unit, name)| {
                let count = ms / unit;
                let plural = if count == 1 { "" } else { "s" };
                format!("{ms} milliseconds ({count} {name}{plural})")
            },
        )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::spoken;

    #[test]
    fn a_span_is_read_in_milliseconds_and_its_largest_whole_unit() {
        assert_eq!(
            spoken(Duration::from_hours(12)),
            "43200000 milliseconds (12 hours)"
        );
        assert_eq!(
            spoken(Duration::from_secs(90)),
            "90000 milliseconds (90 seconds)"
        );
        assert_eq!(
            spoken(Duration::from_mins(1)),
            "60000 milliseconds (1 minute)"
        );
        assert_eq!(spoken(Duration::from_millis(250)), "250 milliseconds");
    }
}
