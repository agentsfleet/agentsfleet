//! Renders pinned Postgres memory (`identity`, `rules`, `core`) and seeded
//! semantic recall entries (`semantic`) into clearly separated prompt blocks
//! (`M269_001` §2).
//!
//! Pinned `identity` and `rules` always stay distinct from Mem0 semantic recall
//! so extracted turn memories never acquire authority over standing directives.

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
    /// within [`LOAD_WINDOW_BYTES`]; `None` when none exist.
    pub(super) fn of(window: &'w [MemoryDelta<'w>]) -> Option<Self> {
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

        if identity.is_empty() && rules.is_empty() && core.is_empty() && semantic.is_empty() {
            None
        } else {
            Some(Self {
                identity,
                rules,
                core,
                semantic,
            })
        }
    }
}

impl fmt::Display for MemoryBlocks<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sections = [
            (IDENTITY_HEADING, &self.identity, true),
            (RULES_HEADING, &self.rules, true),
            (PINNED_MEMORY, &self.core, true),
            (SEMANTIC_MEMORY, &self.semantic, false),
        ];
        let mut first = true;
        for (heading, entries, show_key) in sections {
            if entries.is_empty() {
                continue;
            }
            if !first {
                f.write_str("\n\n")?;
            }
            first = false;
            f.write_str(heading)?;
            for entry in entries {
                if show_key {
                    write!(f, "\n- {}: {}", entry.key, entry.content)?;
                } else {
                    write!(f, "\n- {}", entry.content)?;
                }
            }
        }
        Ok(())
    }
}
