//! Renders pinned standing memory (`identity`, `rules`, `core`) separately
//! from per-turn recalled semantic memory (`semantic`).
//!
//! Splitting standing directives from recalled facts keeps the stable prompt
//! prefix cacheable across turns and prevents extracted facts from acquiring
//! authority over standing directives.

use std::fmt;

use af_wire::memory::{LOAD_WINDOW_BYTES, MemoryDelta, PINNED_CATEGORY};

const IDENTITY_HEADING: &str = "## Identity";
const RULES_HEADING: &str = "## Standing rules";
const PINNED_MEMORY: &str = "## Pinned memory";
const SEMANTIC_MEMORY: &str = "## Relevant memory";

const CATEGORY_IDENTITY: &str = "identity";
const CATEGORY_RULES: &str = "rules";
const CATEGORY_SEMANTIC: &str = "semantic";

/// Structured prompt blocks built from the run's memory seed.
pub(super) struct MemoryBlocks<'w> {
    identity: Vec<&'w MemoryDelta<'w>>,
    rules: Vec<&'w MemoryDelta<'w>>,
    core: Vec<&'w MemoryDelta<'w>>,
    semantic: Vec<&'w MemoryDelta<'w>>,
}

impl<'w> MemoryBlocks<'w> {
    /// Collects pinned (`identity`, `rules`, `core`) and seeded semantic entries
    /// within [`LOAD_WINDOW_BYTES`].
    pub(super) fn of(window: &'w [MemoryDelta<'w>]) -> Self {
        let mut spent = 0_usize;
        let mut identity = Vec::new();
        let mut rules = Vec::new();
        let mut core = Vec::new();
        let mut semantic = Vec::new();

        for entry in window {
            let bucket = match entry.category.as_ref() {
                CATEGORY_IDENTITY => &mut identity,
                CATEGORY_RULES => &mut rules,
                PINNED_CATEGORY => &mut core,
                CATEGORY_SEMANTIC => &mut semantic,
                _ => continue,
            };
            spent = spent.saturating_add(entry.bytes());
            if spent > LOAD_WINDOW_BYTES {
                break;
            }
            bucket.push(entry);
        }

        Self {
            identity,
            rules,
            core,
            semantic,
        }
    }

    /// Renders stable standing directives (`identity`, `rules`, `core`) for the cached prefix.
    pub(super) fn render_pinned(&self) -> Option<String> {
        render_groups(&[
            (IDENTITY_HEADING, &self.identity, true),
            (RULES_HEADING, &self.rules, true),
            (PINNED_MEMORY, &self.core, true),
        ])
    }

    /// Renders per-turn semantic recall hits for the volatile tail.
    pub(super) fn render_relevant(&self) -> Option<String> {
        render_groups(&[(SEMANTIC_MEMORY, &self.semantic, false)])
    }
}

fn render_groups(groups: &[(&str, &[&MemoryDelta<'_>], bool)]) -> Option<String> {
    let mut out = String::new();
    for (heading, entries, show_key) in groups {
        if entries.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(heading);
        for entry in *entries {
            let written = if *show_key {
                fmt::Write::write_fmt(
                    &mut out,
                    format_args!("\n- {}: {}", entry.key, entry.content),
                )
            } else {
                fmt::Write::write_fmt(&mut out, format_args!("\n- {}", entry.content))
            };
            if written.is_err() {
                break;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}
