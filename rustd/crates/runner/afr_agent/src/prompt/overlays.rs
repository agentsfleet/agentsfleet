//! Rendering of merged or truncated child `share` overlays for the waking
//! parent's system prompt.

use std::fmt::Write as _;

use af_wire::subagent_verb::ShareOverlay;

const OVERLAY_REPO_HEADER: &str = "# AGENTSFLEET_OVERLAY_REPO ";
const OVERLAY_TRUNCATED_MARKER: &str = "# AGENTSFLEET_OVERLAY_TRUNCATED";
/// Cap on truncated overlay summary text embedded in the waking parent's prompt.
// not a limit: presentation cap for already-bounded --stat warning in prompt
const OVERLAY_WARNING_SUMMARY_MAX_BYTES: usize = 4 * 1024;

#[derive(Default)]
struct ParsedOverlay<'a> {
    applied_repos: Vec<&'a str>,
    truncated_sections: Vec<(Option<&'a str>, &'a str)>,
}

/// Renders the `## Subagent workspace overlays merged` prompt section when one
/// or more settled child `share` overlays accompany the waking parent turn.
pub(super) fn overlays_block(overlays: &[ShareOverlay<'_>]) -> Option<String> {
    if overlays.is_empty() {
        return None;
    }
    let mut text = String::from("## Subagent workspace overlays merged");
    for overlay in overlays {
        let parsed = overlay
            .diff_patch
            .as_deref()
            .map_or_else(ParsedOverlay::default, parse_overlay);
        if parsed.truncated_sections.is_empty() {
            let Ok(()) = write!(
                text,
                "\n- {} ({}) from branch {}",
                overlay.role, overlay.child_lane_id, overlay.branch
            ) else {
                continue;
            };
            continue;
        }
        if !parsed.applied_repos.is_empty() {
            let applied = parsed.applied_repos.join(", ");
            let Ok(()) = write!(
                text,
                "\n- {} ({}) from branch {} (applied for: {applied})",
                overlay.role, overlay.child_lane_id, overlay.branch
            ) else {
                continue;
            };
        }
        for (repo, notice) in parsed.truncated_sections {
            let summary_end =
                notice.floor_char_boundary(OVERLAY_WARNING_SUMMARY_MAX_BYTES.min(notice.len()));
            let summary = notice.get(..summary_end).unwrap_or_default().trim();
            let (repo_suffix, notice_path) = repo.map_or_else(
                || {
                    (
                        String::new(),
                        format!(
                            ".agentsfleet_overlay_{}_truncated.txt",
                            overlay.child_lane_id
                        ),
                    )
                },
                |cwd| {
                    let path = if cwd == "." {
                        format!(
                            ".agentsfleet_overlay_{}_truncated.txt",
                            overlay.child_lane_id
                        )
                    } else {
                        format!(
                            "{cwd}/.agentsfleet_overlay_{}_truncated.txt",
                            overlay.child_lane_id
                        )
                    };
                    (format!(" (repo `{cwd}`)"), path)
                },
            );
            let Ok(()) = write!(
                text,
                "\n- {} ({}) from branch {}{repo_suffix}: WARNING — diff exceeded the inline \
                 overlay limit and was NOT applied automatically. Review the summary below or \
                 inspect {notice_path}:\n{summary}",
                overlay.role, overlay.child_lane_id, overlay.branch
            ) else {
                continue;
            };
        }
    }
    Some(text)
}

fn parse_overlay(patch: &str) -> ParsedOverlay<'_> {
    if !patch.starts_with(OVERLAY_REPO_HEADER) {
        let truncated_sections = if patch.starts_with(OVERLAY_TRUNCATED_MARKER) {
            vec![(None, patch)]
        } else {
            Vec::new()
        };
        return ParsedOverlay {
            applied_repos: Vec::new(),
            truncated_sections,
        };
    }
    let mut applied_repos = Vec::new();
    let mut truncated_sections = Vec::new();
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
            if body.starts_with(OVERLAY_TRUNCATED_MARKER) {
                truncated_sections.push((Some(cwd), body));
            } else {
                applied_repos.push(cwd);
            }
        }
        offset = next_header;
        if offset >= patch.len() {
            break;
        }
    }
    ParsedOverlay {
        applied_repos,
        truncated_sections,
    }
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
