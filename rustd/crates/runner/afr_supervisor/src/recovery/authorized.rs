//! Restore links authorized ahead of the windows that read them.
//!
//! ```text
//!   order    o1 … o256 │ o257 … o512 │ …   one authorization names up to CHECKPOINT_BATCH
//!   window   o1 … o8                       at most READ_WINDOW downloads in flight
//!   a link that would expire inside one download's timeout is authorized again
//! ```
//!
//! Authorization is a daemon round trip and a download is a bucket round
//! trip, so the two are batched apart: an authorization fetches the links of
//! the window being read and of the objects after it, while downloads stay a
//! window at a time, which is what bounds a restore's plaintext in memory.

use super::Object;
use af_wire::durable_task::CHECKPOINT_BATCH;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// The longest one download may take (`Transfers`'s request timeout). A link
/// that expires sooner than this is authorized again before it is read.
pub(super) const READ_MARGIN: Duration = super::transfer::REQUEST_TIMEOUT;

/// The objects a restore reads, in the order it reads them, and the links
/// authorized for those it has not read yet.
#[derive(Debug, Default)]
pub(super) struct Authorized {
    /// Every object the restore will name, in read order; empty when the
    /// reader did not say, and then each window is authorized alone.
    order: Vec<String>,
    /// The first object of `order` no authorization has named.
    cursor: usize,
    /// Links fetched and not yet read.
    held: BTreeMap<String, Object>,
}

impl Authorized {
    /// Starts a restore that reads `order`, forgetting any earlier one.
    pub(super) fn expect(&mut self, order: Vec<String>) {
        self.order = order;
        self.cursor = 0;
        self.held.clear();
    }

    /// The objects the next authorization names before `window` is read:
    /// each of the window's objects without a link that outlives a read,
    /// then the objects after them in read order, up to one batch. None when
    /// every link the window needs is held.
    pub(super) fn wanted(&mut self, window: &[String], now: jiff::Timestamp) -> Vec<String> {
        let mut wanted: BTreeSet<String> = window
            .iter()
            .filter(|id| !self.fresh(id, now))
            .cloned()
            .collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        while wanted.len() < CHECKPOINT_BATCH {
            let Some(id) = self.order.get(self.cursor) else {
                break;
            };
            if !self.fresh(id, now) {
                wanted.insert(id.clone());
            }
            self.cursor += 1;
        }
        wanted.into_iter().collect()
    }

    /// Keeps `objects`' links for the windows that read them.
    pub(super) fn hold(&mut self, objects: Vec<Object>) {
        for object in objects {
            self.held.insert(object.object_id.clone(), object);
        }
    }

    /// The held links of `window`'s distinct objects, each removed as it is
    /// handed out; `None` when one is missing.
    pub(super) fn take(&mut self, window: &[String]) -> Option<Vec<Object>> {
        let unique: BTreeSet<&String> = window.iter().collect();
        if unique.iter().any(|id| !self.held.contains_key(*id)) {
            return None;
        }
        Some(
            unique
                .into_iter()
                .filter_map(|id| self.held.remove(id))
                .collect(),
        )
    }

    /// How many links are held and not yet read.
    #[cfg(test)]
    pub(super) fn held(&self) -> usize {
        self.held.len()
    }

    /// Whether `id`'s held link outlives one read started at `now`.
    fn fresh(&self, id: &str, now: jiff::Timestamp) -> bool {
        self.held.get(id).is_some_and(|object| {
            object.transfer.as_ref().is_some_and(|transfer| {
                af_core::clock::elapsed(now, transfer.expires_at) > READ_MARGIN
            })
        })
    }
}

#[cfg(test)]
#[path = "authorized_tests.rs"]
mod tests;
