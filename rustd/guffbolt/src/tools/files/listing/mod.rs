//! `ls`, `find` and `grep`: looking around the working directory without changing
//! it.
//!
//! `ls` lists one directory through the environment's file calls. `find` and
//! `grep` ask the environment for one search, which walks where the files
//! are, skips `.git` and what `.gitignore` names, and follows no link; no
//! `find` or `rg` process is started. Every answer is cut to a command's
//! output budget, and says when the environment cut it first.

mod grep;

use std::borrow::Cow;

use schemars::JsonSchema;
use serde::Deserialize;

use super::{Answer, failed, inside, settled};
use crate::tool::ToolOutput;
use crate::tools::env::{EntryKind, Env, Found, Hit, Search as Query, glob_matcher};
use crate::tools::process::output;
use crate::tools::{Context, Handler, Limits, Schema, code};

pub use self::grep::{Grep, Lines};

/// The entries `ls` answers with when the model names no limit.
const LS_DEFAULT: usize = 500;
/// The paths `find` answers with when the model names no limit.
const FIND_DEFAULT: usize = 1000;
/// The root, as a call names it.
const HERE: &str = ".";
/// What an answer that stopped at its limit says last.
const LIMIT_REACHED: &str = "... limit reached; narrow the path or the pattern";
/// What a search the environment cut short says last.
const WALK_CUT: &str = "... the walk stopped early; narrow the path";

/// `ls`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Directory {
    /// The directory to list, relative to the working directory: the working
    /// directory when absent.
    #[serde(default)]
    path: Option<String>,
    /// The most entries to list: 500 when absent.
    #[serde(default)]
    limit: Option<usize>,
}

/// `find`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Search {
    /// A glob the path must match, relative to `path`: `*` within one
    /// directory, `**` across them, `?` one character; such as `**/*.rs`.
    pattern: String,
    /// The directory to search, relative to the working directory: the
    /// working directory when absent.
    #[serde(default)]
    path: Option<String>,
    /// The most paths to answer with: 1000 when absent.
    #[serde(default)]
    limit: Option<usize>,
}

/// Lists a directory.
#[derive(Debug, Clone, Copy)]
pub struct Ls<'run> {
    backend: &'run dyn Env,
    default_limit: usize,
    default_output_bytes: usize,
}

impl<'run> Ls<'run> {
    /// Lists a directory over `backend`.
    #[must_use]
    pub const fn new(backend: &'run dyn Env) -> Self {
        Self {
            backend,
            default_limit: LS_DEFAULT,
            default_output_bytes: Limits::DEFAULT.default_output_bytes,
        }
    }

    /// Overrides default entry count and output byte budget from `limits`.
    #[must_use]
    pub const fn with_limits(mut self, limits: Limits) -> Self {
        self.default_limit = limits.default_ls_entries;
        self.default_output_bytes = limits.default_output_bytes;
        self
    }
}

impl Handler for Ls<'_> {
    const NAME: &'static str = "ls";
    const DESCRIPTION: &'static str = "List a directory in the working directory, sorted by \
        name, a directory marked with a trailing slash. Dotfiles are listed. At most `limit` \
        entries (500 when absent).";
    type Arguments = Directory;

    fn schema(&self) -> Schema {
        let default = self.default_limit;
        Schema::of::<Directory>(Self::DESCRIPTION)
            .with_description(format!(
                "List a directory in the working directory, sorted by name, a directory marked \
                 with a trailing slash. Dotfiles are listed. At most `limit` entries \
                 ({default} when absent)."
            ))
            .with_argument(
                "limit",
                format!("The most entries to list: {default} when absent."),
            )
    }

    async fn run(&self, arguments: Directory, _context: Context<'_>) -> ToolOutput {
        settled(
            list(
                self.backend,
                &arguments,
                self.default_limit,
                self.default_output_bytes,
            )
            .await,
        )
    }
}

async fn list(
    env: &dyn Env,
    arguments: &Directory,
    default_limit: usize,
    default_output_bytes: usize,
) -> Answer {
    let path = start(env, arguments.path.as_deref())?;
    let listing = env
        .list_dir(path)
        .await
        .map_err(|failure| failed(&failure))?;
    let mut names: Vec<String> = listing
        .entries
        .iter()
        .map(|entry| match entry.kind {
            EntryKind::Directory => format!("{}/", entry.name),
            EntryKind::File | EntryKind::Symlink | EntryKind::Other => entry.name.clone(),
        })
        .collect();
    names.sort_unstable();
    let limit = arguments.limit.unwrap_or(default_limit);
    let cut = names.len() > limit || listing.truncated;
    names.truncate(limit);
    Ok(ToolOutput::succeeded(answer(
        env,
        names,
        cut.then_some(LIMIT_REACHED),
        default_output_bytes,
    )))
}

/// Finds files by a glob.
#[derive(Debug, Clone, Copy)]
pub struct Find<'run> {
    backend: &'run dyn Env,
    default_limit: usize,
    default_output_bytes: usize,
}

impl<'run> Find<'run> {
    /// Finds files by glob over `backend`.
    #[must_use]
    pub const fn new(backend: &'run dyn Env) -> Self {
        Self {
            backend,
            default_limit: FIND_DEFAULT,
            default_output_bytes: Limits::DEFAULT.default_output_bytes,
        }
    }

    /// Overrides default path count and output byte budget from `limits`.
    #[must_use]
    pub const fn with_limits(mut self, limits: Limits) -> Self {
        self.default_limit = limits.default_find_entries;
        self.default_output_bytes = limits.default_output_bytes;
        self
    }
}

impl Handler for Find<'_> {
    const NAME: &'static str = "find";
    const DESCRIPTION: &'static str = "Find files in the working directory whose path matches \
        a glob, such as `**/*.rs`, and read back their paths relative to the directory searched. \
        `.git` and what `.gitignore` names are skipped. At most `limit` paths (1000 when absent).";
    type Arguments = Search;

    fn schema(&self) -> Schema {
        let default = self.default_limit;
        Schema::of::<Search>(Self::DESCRIPTION)
            .with_description(format!(
                "Find files in the working directory whose path matches a glob, such as \
                 `**/*.rs`, and read back their paths relative to the directory searched. \
                 `.git` and what `.gitignore` names are skipped. At most `limit` paths \
                 ({default} when absent)."
            ))
            .with_argument(
                "limit",
                format!("The most paths to answer with: {default} when absent."),
            )
    }

    async fn run(&self, arguments: Search, _context: Context<'_>) -> ToolOutput {
        settled(
            find(
                self.backend,
                &arguments,
                self.default_limit,
                self.default_output_bytes,
            )
            .await,
        )
    }
}

async fn find(
    env: &dyn Env,
    arguments: &Search,
    default_limit: usize,
    default_output_bytes: usize,
) -> Answer {
    let search = Query {
        path: start(env, arguments.path.as_deref())?.to_owned(),
        glob: Some(glob(&arguments.pattern)?),
        pattern: None,
        limit: arguments.limit.unwrap_or(default_limit),
    };
    let found = env
        .search(&search)
        .await
        .map_err(|failure| failed(&failure))?;
    let note = if found.limited {
        Some(LIMIT_REACHED)
    } else {
        found.cut.then_some(WALK_CUT)
    };
    Ok(ToolOutput::succeeded(answer(
        env,
        shown(found, Limits::DEFAULT.default_grep_line_chars),
        note,
        default_output_bytes,
    )))
}

/// The path a call starts from: the model's, checked, or the root.
fn start<'p>(env: &dyn Env, path: Option<&'p str>) -> Result<&'p str, ToolOutput> {
    match path {
        Some(path) if !path.is_empty() && path != HERE => inside(env, path),
        _root => Ok(HERE),
    }
}

/// `glob` as a search matches it, against whole relative paths: a glob with
/// no directory in it matches a file's name at any depth. One `globset`
/// cannot compile is refused rather than sent.
fn glob(glob: &str) -> Result<String, ToolOutput> {
    let glob = if glob.contains('/') || glob.starts_with("**") {
        Cow::Borrowed(glob)
    } else {
        Cow::Owned(format!("**/{glob}"))
    };
    glob_matcher(&glob)
        .map_err(|refused| ToolOutput::failed(code::INVALID_ARGUMENTS, &refused.to_string()))?;
    Ok(glob.into_owned())
}

/// What a search found, one line each: a file by its path, a line as
/// `path:line: text`.
fn shown(found: Found, line_chars: usize) -> Vec<String> {
    found
        .hits
        .into_iter()
        .map(|hit| match hit {
            Hit::File(path) => path,
            Hit::Line { path, number, text } => grep::shown_line(&path, number, text, line_chars),
        })
        .collect()
}

/// `lines`, one to a line, cut to a command's output budget in `env`, with
/// `note` last when there is one.
fn answer(
    env: &dyn Env,
    lines: Vec<String>,
    note: Option<&str>,
    default_output_bytes: usize,
) -> String {
    let budget = output::budget_with_default(None, env.edge_bytes(), default_output_bytes);
    let mut said = String::new();
    for line in lines {
        if said.len() + line.len() + 1 > budget {
            return output::with_line(said, LIMIT_REACHED);
        }
        said = output::with_line(said, &line);
    }
    match note {
        Some(note) => output::with_line(said, note),
        None => said,
    }
}
