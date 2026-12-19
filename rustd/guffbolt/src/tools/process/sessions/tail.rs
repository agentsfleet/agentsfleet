//! Bounded host-side output tail buffer for backgrounded processes.
//!
//! Keeps at most `cap` bytes (default 512 KiB `EDGE_BYTES`) in host RAM so guest
//! memory stays unbuffered while `manage_process(status)` and `ProcessEvent`
//! carry the most recent output tail.

use std::collections::VecDeque;

/// Rolling byte buffer capped at `cap` bytes, counting every dropped byte.
#[derive(Debug)]
pub(super) struct TailBuffer {
    bytes: VecDeque<u8>,
    cap: usize,
    omitted: u64,
}

impl TailBuffer {
    /// Creates an empty tail buffer capped at `cap` bytes (at least 1 KiB).
    pub(super) fn new(cap: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            cap: cap.max(1024),
            omitted: 0,
        }
    }

    /// Appends `chunk`, evicting the oldest bytes when exceeding `cap`.
    pub(super) fn push(&mut self, chunk: &[u8]) {
        if chunk.len() >= self.cap {
            let overflow = self
                .bytes
                .len()
                .saturating_add(chunk.len().saturating_sub(self.cap));
            self.omitted = self
                .omitted
                .saturating_add(u64::try_from(overflow).unwrap_or(u64::MAX));
            self.bytes.clear();
            let start = chunk.len() - self.cap;
            self.bytes.extend(chunk.get(start..).unwrap_or_default());
            return;
        }
        let excess = self
            .bytes
            .len()
            .saturating_add(chunk.len())
            .saturating_sub(self.cap);
        if excess > 0 {
            self.bytes.drain(..excess);
            self.omitted = self
                .omitted
                .saturating_add(u64::try_from(excess).unwrap_or(u64::MAX));
        }
        self.bytes.extend(chunk);
    }

    /// Records `bytes` omitted upstream by the environment's event store.
    pub(super) const fn note_omitted(&mut self, bytes: u64) {
        self.omitted = self.omitted.saturating_add(bytes);
    }

    /// Renders the retained tail as lossy UTF-8, bounded to `max_bytes`.
    pub(super) fn render(&self, max_bytes: usize) -> String {
        let len = self.bytes.len();
        let skip = len.saturating_sub(max_bytes);
        let mut slice = Vec::with_capacity(len.saturating_sub(skip));
        let (first, second) = self.bytes.as_slices();
        if skip < first.len() {
            slice.extend_from_slice(first.get(skip..).unwrap_or_default());
            slice.extend_from_slice(second);
        } else {
            let second_skip = skip.saturating_sub(first.len());
            slice.extend_from_slice(second.get(second_skip..).unwrap_or_default());
        }
        let mut leading = 0;
        if skip > 0 {
            while slice
                .get(leading)
                .is_some_and(|&byte| (byte & 0b1100_0000) == 0b1000_0000)
            {
                leading += 1;
            }
        }
        let text = String::from_utf8_lossy(slice.get(leading..).unwrap_or_default());
        let dropped = self
            .omitted
            .saturating_add(u64::try_from(skip + leading).unwrap_or(u64::MAX));
        if dropped == 0 {
            return text.into_owned();
        }
        if text.is_empty() {
            format!("... {dropped} earlier bytes omitted ...")
        } else {
            format!("... {dropped} earlier bytes omitted ...\n{text}")
        }
    }
}
