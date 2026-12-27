//! Bounded framing, truncation-notice formatting, and section parsing for
//! runner-mediated `share` subagent diff overlays.

use af_wire::subagent_verb::SubagentContext;

/// Maximum diff patch carried inline on a `share` subagent's terminal report.
// limit: SA04
pub(super) const SHARE_OVERLAY_MAX_BYTES: usize = 4 * 1024 * 1024;
/// Cap for the `git diff --cached --stat` fallback summary when an inline diff
/// exceeds [`SHARE_OVERLAY_MAX_BYTES`].
// not a limit: caps fallback stat summary inside an already-bounded overlay
pub(super) const TRUNCATED_STAT_MAX_BYTES: usize = 64 * 1024;
/// Section header framing per-repository diffs in multi-repo overlays.
pub(super) const OVERLAY_REPO_HEADER: &str = "# AGENTSFLEET_OVERLAY_REPO ";
/// Marker emitted when a repository's diff exceeded [`SHARE_OVERLAY_MAX_BYTES`]
/// and could not be applied automatically.
pub(super) const OVERLAY_TRUNCATED_HEADER: &str = "# AGENTSFLEET_OVERLAY_TRUNCATED";
/// Minimum body bytes reserved per remaining repository in a multi-repo overlay
/// so every overflowing repository can still emit a header and warning notice
/// within [`SHARE_OVERLAY_MAX_BYTES`].
// not a limit: internal framing reservation inside SHARE_OVERLAY_MAX_BYTES
const MIN_TRUNCATED_BODY_RESERVE: usize = OVERLAY_TRUNCATED_HEADER.len() + 1 + 256;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum RepoDiff {
    Patch(String),
    Truncated { stat: String },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum OverlaySection<'a> {
    Patch(&'a str),
    Truncated(&'a str),
}

/// Incrementally assembles a multi-repo overlay while strictly keeping total
/// byte length within `limit` (typically [`SHARE_OVERLAY_MAX_BYTES`]).
pub(super) struct OverlayAssembler {
    buf: String,
    limit: usize,
}

impl OverlayAssembler {
    pub(super) const fn new(limit: usize) -> Self {
        Self {
            buf: String::new(),
            limit,
        }
    }

    const fn remaining(&self) -> usize {
        self.limit.saturating_sub(self.buf.len())
    }

    /// Byte budget available for `cwd`'s raw diff body after accounting for its
    /// section header, a trailing newline, and minimal truncation notices for
    /// `future_repos`.
    pub(super) fn patch_budget_for(&self, cwd: &str, future_repos: &[String]) -> usize {
        let overhead = repo_header_len(cwd)
            .saturating_add(1)
            .saturating_add(future_reserve(future_repos));
        self.remaining().saturating_sub(overhead)
    }

    fn push_section(&mut self, cwd: &str, body: &str) {
        self.buf.push_str(OVERLAY_REPO_HEADER);
        self.buf.push_str(cwd);
        self.buf.push('\n');
        self.buf.push_str(body);
        if !body.ends_with('\n') {
            self.buf.push('\n');
        }
    }

    /// Appends one repository section while strictly preserving `self.buf.len() <= self.limit`.
    pub(super) fn push(&mut self, cwd: &str, diff: RepoDiff, future_repos: &[String]) {
        let header_len = repo_header_len(cwd);
        let rem = self.remaining();
        if rem <= header_len {
            return;
        }
        let max_body = rem.saturating_sub(header_len);
        let reserved = future_reserve(future_repos);
        let body_budget = rem.saturating_sub(header_len.saturating_add(reserved));
        let notice = match diff {
            RepoDiff::Patch(patch) => {
                let trailing = usize::from(!patch.ends_with('\n'));
                if patch.len().saturating_add(trailing) <= max_body {
                    self.push_section(cwd, &patch);
                    return;
                }
                format_truncated_notice(cwd, "", body_budget)
            }
            RepoDiff::Truncated { stat } => format_truncated_notice(cwd, &stat, body_budget),
        };
        if !notice.is_empty() {
            self.push_section(cwd, &notice);
        }
    }

    pub(super) fn finish(self) -> Option<String> {
        (!self.buf.is_empty()).then_some(self.buf)
    }
}

const fn repo_header_len(cwd: &str) -> usize {
    OVERLAY_REPO_HEADER.len() + cwd.len() + 1
}

fn future_reserve(future_repos: &[String]) -> usize {
    future_repos.iter().fold(0usize, |acc, repo| {
        acc.saturating_add(repo_header_len(repo).saturating_add(MIN_TRUNCATED_BODY_RESERVE))
    })
}

/// Formats an explicit truncation notice capped strictly at `max_bytes`.
pub(super) fn format_truncated_notice(cwd: &str, stat: &str, max_bytes: usize) -> String {
    if max_bytes == 0 {
        return String::new();
    }
    let mut notice = format!(
        "{OVERLAY_TRUNCATED_HEADER}\n\
         # Warning: diff for '{cwd}' could not fit the {SHARE_OVERLAY_MAX_BYTES}-byte UTF-8 overlay \
         limit and was not applied automatically.\n"
    );
    if stat.trim().is_empty() {
        notice.push_str("# Summary: git diff --cached --stat was unavailable.\n");
    } else {
        notice.push_str("# Summary (git diff --cached --stat):\n");
        notice.push_str(stat);
        if !notice.ends_with('\n') {
            notice.push('\n');
        }
    }
    if notice.len() <= max_bytes {
        return notice;
    }
    let suffix = "\n# ... summary truncated to fit overlay limit\n";
    if max_bytes > suffix.len() + OVERLAY_TRUNCATED_HEADER.len() {
        let cut = notice.floor_char_boundary(max_bytes - suffix.len());
        notice.truncate(cut);
        notice.push_str(suffix);
    } else {
        let cut = notice.floor_char_boundary(max_bytes.saturating_sub(1));
        notice.truncate(cut);
        if notice.len() < max_bytes {
            notice.push('\n');
        }
    }
    notice
}

/// Splits a single-repo or multi-repo overlay payload into typed per-repo sections.
pub(super) fn parse_overlay_sections<'a>(
    patch: &'a str,
    default_cwd: &'a str,
) -> Vec<(&'a str, OverlaySection<'a>)> {
    if !patch.starts_with(OVERLAY_REPO_HEADER) {
        let section = if patch.starts_with(OVERLAY_TRUNCATED_HEADER) {
            OverlaySection::Truncated(patch)
        } else {
            OverlaySection::Patch(patch)
        };
        return vec![(default_cwd, section)];
    }
    let mut sections = Vec::new();
    let mut offset = 0;
    while let Some(rest) = patch.get(offset..) {
        let Some(after_header) = rest.strip_prefix(OVERLAY_REPO_HEADER) else {
            break;
        };
        let Some(newline_pos) = after_header.find('\n') else {
            break;
        };
        let cwd = after_header.get(..newline_pos).unwrap_or_default().trim();
        let body_start = offset + OVERLAY_REPO_HEADER.len() + newline_pos + 1;
        let next_header = patch
            .get(body_start..)
            .and_then(find_next_repo_header)
            .map_or(patch.len(), |rel| body_start + rel);
        let body = patch.get(body_start..next_header).unwrap_or_default();
        if !cwd.is_empty() && !body.trim().is_empty() {
            let section = if body.starts_with(OVERLAY_TRUNCATED_HEADER) {
                OverlaySection::Truncated(body)
            } else {
                OverlaySection::Patch(body)
            };
            sections.push((cwd, section));
        }
        offset = next_header;
        if offset >= patch.len() {
            break;
        }
    }
    sections
}

fn find_next_repo_header(tail: &str) -> Option<usize> {
    let mut search = 0;
    while let Some(rel) = tail.get(search..)?.find(OVERLAY_REPO_HEADER) {
        let pos = search + rel;
        if pos == 0 || tail.as_bytes().get(pos.saturating_sub(1)) == Some(&b'\n') {
            return Some(pos);
        }
        search = pos + OVERLAY_REPO_HEADER.len();
    }
    None
}

/// Validates a child lane identifier before embedding it in a sandbox filename.
pub(super) fn is_safe_lane_component(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Returns true when `oid` is a valid SHA-1 (40 hex chars) or SHA-256 (64 hex chars) commit OID.
pub(super) fn is_hex_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Joins an overlay helper filename onto `cwd`, keeping `"."` root-relative.
pub(super) fn overlay_file_path(cwd: &str, filename: &str) -> String {
    if cwd == "." {
        filename.to_owned()
    } else {
        format!("{cwd}/{filename}")
    }
}

/// Hardened `git` prefix disabling tenant hooks, fsmonitor, and `file:` transport.
pub(super) const GIT_SAFE_ARGS: [&str; 6] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "protocol.file.allow=never",
];

/// Resolves the branch name used by a `share`-mode subagent.
pub(super) fn share_branch_name(ctx: &SubagentContext<'_>) -> String {
    ctx.share_branch.as_deref().map_or_else(
        || format!("agentsfleet/subagent/{}", ctx.lane_id),
        str::to_owned,
    )
}

/// Builds `git diff --cached <flag> [base_oid --]` arguments for `capture_repo_diff`.
pub(super) fn git_cached_diff_args<'a>(
    flag: &'static str,
    base_oid: Option<&'a str>,
) -> Vec<&'a str> {
    base_oid.filter(|oid| is_hex_oid(oid)).map_or_else(
        || vec!["diff", "--cached", flag],
        |base| vec!["diff", "--cached", flag, base, "--"],
    )
}
