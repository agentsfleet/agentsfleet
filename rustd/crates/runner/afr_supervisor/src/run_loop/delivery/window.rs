//! Share a byte budget across a reply's deliveries. Measure completed work
//! over a full window before admitting more, and back off on congestion.
use af_guest_wire::protocol::MAX_READ_BYTES;
use af_wire::artifact::BLOCK_BYTES;
use std::time::Duration;
use tokio::time::Instant;

pub(super) struct Window {
    width: usize,
    budget: usize,
    started: Instant,
    remaining: usize,
    completed: u64,
    previous: Option<u128>,
}

impl Window {
    pub(super) fn new(files: usize) -> Self {
        // Guest capture keeps a read and a write buffer. Background uploads
        // also acquire their actual payload size before filling the HTTP body.
        let budget = files
            .saturating_mul(usize::try_from(MAX_READ_BYTES / (2 * BLOCK_BYTES)).unwrap_or(1))
            .max(1);
        let width = files.clamp(1, budget);
        Self {
            width,
            budget,
            started: Instant::now(),
            remaining: width,
            completed: 0,
            previous: None,
        }
    }

    pub(super) fn available(&self) -> usize {
        self.width.min(memory_slots()).max(1)
    }

    pub(super) fn observe(&mut self, bytes: u64, congestion: bool) {
        self.completed = self.completed.saturating_add(bytes);
        self.remaining = self.remaining.saturating_sub(1);
        if congestion || self.remaining == 0 {
            let now = Instant::now();
            self.adjust(now.duration_since(self.started), congestion);
            self.remaining = self.width;
            self.started = now;
            self.completed = 0;
        }
    }

    fn adjust(&mut self, elapsed: Duration, congestion: bool) {
        let rate = u128::from(self.completed) * 1_000_000_000 / elapsed.as_nanos().max(1);
        if congestion {
            self.width = (self.width / 2).max(1);
            self.previous = None;
        } else {
            let previous = self.previous.replace(rate);
            self.width = if previous.is_some_and(|last| rate < last) {
                self.width.saturating_sub(1).max(1)
            } else {
                self.width.saturating_add(1).min(self.budget)
            };
        }
    }
}

#[cfg(target_os = "linux")]
fn memory_slots() -> usize {
    let info = rustix::system::sysinfo();
    let free = memory_bytes(info.freeram, info.mem_unit);
    usize::try_from(free / (2 * BLOCK_BYTES)).unwrap_or(usize::MAX)
}
#[cfg(target_os = "linux")]
fn memory_bytes(units: impl Into<u64>, size: impl Into<u64>) -> u64 {
    units.into().saturating_mul(size.into())
}
#[cfg(not(target_os = "linux"))]
const fn memory_slots() -> usize {
    usize::MAX
}

#[cfg(test)]
mod tests {
    use super::{Duration, Window};
    #[tokio::test(start_paused = true)]
    async fn artifact_window_grows_under_load_and_backs_off_on_stalls() {
        let mut w = Window::new(2);
        assert!((1..=2).contains(&w.available()));
        w.observe(1024, false);
        assert_eq!(w.width, 2);
        tokio::time::advance(Duration::from_secs(1)).await;
        w.observe(1024, false);
        assert_eq!(w.width, 3);
        tokio::time::advance(Duration::from_secs(1)).await;
        for _ in 0..3 {
            w.observe(1024, false);
        }
        assert_eq!(w.width, 4);
        tokio::time::advance(Duration::from_secs(5)).await;
        for _ in 0..4 {
            w.observe(1024, false);
        }
        assert_eq!(w.width, 3);
        w.observe(0, true);
        assert_eq!(w.width, 1);
        for _ in 0..100 {
            w.observe(1024, false);
        }
        assert_eq!(w.width, w.budget);
    }
}
