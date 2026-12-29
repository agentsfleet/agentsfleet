//! Report the workspace the parent actually received. The patch itself is
//! untrusted data and must never become part of the system instructions.

use std::fmt::Write as _;

/// Result of attempting one repository section in a child overlay.
#[derive(Debug, PartialEq, Eq)]
pub enum OverlayOutcome {
    /// Git applied the patch cleanly.
    Applied(String),
    /// The named repository is not bound to the parent.
    UnknownRepository,
    /// The patch could not be staged.
    StageFailed(String),
    /// Git did not apply cleanly. The patch is retained for manual recovery.
    ApplyFailed {
        /// Path to the retained patch.
        path: String,
    },
    /// Only a summary was available.
    Truncated {
        /// Repository the summary describes.
        repo: String,
        /// Location in the parent workspace, only if the write succeeded.
        path: Option<String>,
    },
}

pub(super) fn overlays_block(
    overlay_count: usize,
    results: &[Vec<OverlayOutcome>],
) -> Option<String> {
    if overlay_count == 0 {
        return None;
    }
    let mut text = String::from("## Subagent workspace overlay results");
    for index in 0..overlay_count {
        write!(text, "\n- Overlay {}", index + 1).ok()?;
        let Some(sections) = results.get(index).filter(|v| !v.is_empty()) else {
            text.push_str(": no patch applied");
            continue;
        };
        for section in sections {
            match section {
                OverlayOutcome::Applied(repo) => write!(text, "\n  Applied to {repo}.").ok()?,
                OverlayOutcome::UnknownRepository => {
                    text.push_str("\n  Skipped unknown repository.");
                }
                OverlayOutcome::StageFailed(repo) => {
                    write!(text, "\n  Could not stage patch in {repo}.").ok()?;
                }
                OverlayOutcome::ApplyFailed { path } => write!(
                    text,
                    "\n  Patch did not apply cleanly. Inspect {path} and resolve any conflicts."
                )
                .ok()?,
                OverlayOutcome::Truncated { repo, path } => {
                    write!(
                        text,
                        "\n  Diff for {repo} was truncated and was not applied."
                    )
                    .ok()?;
                    if let Some(path) = path {
                        write!(text, " See {path}.").ok()?;
                    }
                }
            }
        }
    }
    Some(text)
}
