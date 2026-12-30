//! Test keepers for recording, dropped requests and fleet assertions.

use std::sync::Arc;

use af_core::clock::Clock;
use af_core::id::Uuid7;
use tokio::sync::{Notify, mpsc};

use super::{Keeper, Parks};

impl Parks {
    /// [`Parks::start`], counting into `recorder` what the task counts: it is
    /// spawned, so a test's own recording scope never reaches it.
    pub(crate) fn recording(
        clock: Arc<dyn Clock>,
        recorder: Arc<dyn afr_telemetry::Recorder>,
    ) -> Self {
        let (requests, received) = mpsc::unbounded_channel();
        let saturated = Arc::new(Notify::new());
        let keeper = Keeper::new(clock, Arc::clone(&saturated)).run(received);
        tokio::spawn(afr_telemetry::testing::scoped(recorder, keeper));
        Self {
            requests,
            saturated,
        }
    }

    /// A registry whose keeper stops with each request in hand and answers
    /// none, as one that stopped between taking a park and answering it does.
    pub(crate) fn unanswering() -> Self {
        let (requests, mut received) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(request) = received.recv().await {
                drop(request);
            }
        });
        Self {
            requests,
            saturated: Arc::default(),
        }
    }

    pub(crate) async fn fleets(&self) -> Vec<Uuid7> {
        self.snapshot()
            .await
            .into_iter()
            .map(|park| park.fleet)
            .collect()
    }
}
