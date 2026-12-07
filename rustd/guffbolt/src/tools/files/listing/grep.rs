//! `grep`: the lines of the working directory's files that hold a pattern.

use schemars::JsonSchema;
use serde::Deserialize;

use super::{LIMIT_REACHED, answer, glob, shown, start};
use crate::tool::ToolOutput;
use crate::tools::env::{Env, EnvErrorKind, Pattern, Search, line_matcher};
use crate::tools::files::{Answer, failed, settled};
use crate::tools::{Context, Handler, Limits, Schema, code};

/// The matches `grep` answers with when the model names no limit.
const GREP_DEFAULT: usize = 100;
/// The approved per-line display limit, measured in Unicode scalar values.
const LINE_CHARACTERS: usize = 500;

/// `grep`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Lines {
    /// What to look for: a regular expression, or text when `literal`.
    pattern: String,
    /// The directory or file to search, relative to the working directory:
    /// the working directory when absent.
    #[serde(default)]
    path: Option<String>,
    /// Only files whose path matches this glob, such as `*.ts`.
    #[serde(default)]
    glob: Option<String>,
    /// Whether case is ignored: not when absent.
    #[serde(default)]
    ignore_case: bool,
    /// Whether `pattern` is text rather than a regular expression.
    #[serde(default)]
    literal: bool,
    /// Lines to show before and after each matching line, zero when absent.
    #[serde(default)]
    context: usize,
    /// The most matching lines to answer with: 100 when absent.
    #[serde(default)]
    limit: Option<usize>,
}

/// Finds the lines of files that hold a pattern.
#[derive(Debug, Clone, Copy)]
pub struct Grep<'run> {
    backend: &'run dyn Env,
    default_limit: usize,
    line_chars: usize,
    default_output_bytes: usize,
}

impl<'run> Grep<'run> {
    /// Finds matching lines over `backend`.
    #[must_use]
    pub const fn new(backend: &'run dyn Env) -> Self {
        Self {
            backend,
            default_limit: GREP_DEFAULT,
            line_chars: LINE_CHARACTERS,
            default_output_bytes: Limits::DEFAULT.default_output_bytes,
        }
    }

    /// Overrides default match limit, line character cut, and output byte budget from `limits`.
    #[must_use]
    pub const fn with_limits(mut self, limits: Limits) -> Self {
        self.default_limit = limits.default_grep_matches;
        self.line_chars = limits.default_grep_line_chars;
        self.default_output_bytes = limits.default_output_bytes;
        self
    }
}

impl Handler for Grep<'_> {
    const NAME: &'static str = "grep";
    const DESCRIPTION: &'static str = "Search the files in the working directory for a pattern, a \
        regular expression or, with `literal`, text, and read back each matching line as \
        `path:line: text`. `glob` keeps only files whose path matches it. `.git` and what \
        `.gitignore` names are skipped. `limit` counts matches (100 when absent). `context` adds \
        surrounding lines. Lines longer than 500 characters are marked where they are cut.";
    type Arguments = Lines;

    fn schema(&self) -> Schema {
        let default = self.default_limit;
        let line_chars = self.line_chars;
        Schema::of::<Lines>(Self::DESCRIPTION)
            .with_description(format!(
                "Search the files in the working directory for a pattern, a regular expression \
                 or, with `literal`, text, and read back each matching line as `path:line: text`. \
                 `glob` keeps only files whose path matches it. `.git` and what `.gitignore` \
                 names are skipped. `limit` counts matches ({default} when absent). `context` \
                 adds surrounding lines. Lines longer than {line_chars} characters are marked \
                 where they are cut."
            ))
            .with_argument(
                "limit",
                format!("The most matching lines to answer with: {default} when absent."),
            )
    }

    async fn run(&self, arguments: Lines, _context: Context<'_>) -> ToolOutput {
        settled(grep(self, &arguments).await)
    }
}

async fn grep(tool: &Grep<'_>, arguments: &Lines) -> Answer {
    let env = tool.backend;
    let pattern = Pattern {
        text: arguments.pattern.clone(),
        literal: arguments.literal,
        ignore_case: arguments.ignore_case,
        context: arguments.context,
        // One extra character distinguishes a cut from a line exactly at the limit.
        line_chars: Some(tool.line_chars.saturating_add(1)),
    };
    line_matcher(&pattern)
        .map_err(|refused| ToolOutput::failed(code::INVALID_ARGUMENTS, &refused.to_string()))?;
    let search = Search {
        path: start(env, arguments.path.as_deref())?.to_owned(),
        glob: arguments.glob.as_deref().map(glob).transpose()?,
        pattern: Some(pattern),
        limit: arguments.limit.unwrap_or(tool.default_limit),
    };
    let found = match env.search(&search).await {
        Ok(found) => found,
        // A path that is not there holds no line.
        Err(failure) if failure.kind() == EnvErrorKind::NotFound => {
            return Ok(ToolOutput::succeeded(String::new()));
        }
        Err(failure) => return Err(failed(&failure)),
    };
    let note = (found.limited || found.cut).then_some(LIMIT_REACHED);
    Ok(ToolOutput::succeeded(answer(
        env,
        shown(found, tool.line_chars),
        note,
        tool.default_output_bytes,
    )))
}

/// A single numbered result, with any shortened content marked at the cut.
pub(super) fn shown_line(path: &str, number: u64, mut text: String, line_chars: usize) -> String {
    if let Some((end, _)) = text.char_indices().nth(line_chars) {
        text.truncate(end);
        return format!("{path}:{number}: {text} [line cut at {line_chars} characters]");
    }
    format!("{path}:{number}: {text}")
}
