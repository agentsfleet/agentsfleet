//! A compaction's notices: summarizing, resuming once its checkpoint
//! committed, or interrupted. Child summaries stay private; root progress
//! carries no generated notes. A run's window hook emits these, as
//! `context_progress` frames the daemon republishes.

use af_context::{Compaction, Progress};
use af_wire::{
    activity::ActivityFrame,
    context::{ContextProgress, ContextState},
};

use crate::engine::EventSink;

pub(crate) struct Notifications<'a> {
    sink: &'a dyn EventSink,
    generation: u64,
    visible: bool,
    started: bool,
    finished: bool,
}

impl<'a> Notifications<'a> {
    pub(crate) fn new(sink: &'a dyn EventSink, task: &Compaction, visible: bool) -> Self {
        Self {
            sink,
            generation: task.expected_generation.saturating_add(1),
            visible,
            started: false,
            finished: false,
        }
    }

    pub(crate) fn observe(&mut self, progress: Progress) {
        match progress {
            Progress::Read(_) => {}
            Progress::Summarizing => {
                self.started = true;
                self.emit(ContextState::Summarizing);
            }
            Progress::Committed(generation) => {
                self.generation = generation;
                self.finished = true;
                self.emit(ContextState::Resuming);
            }
        }
    }

    /// The same notes are planned again, so nothing was interrupted.
    pub(crate) const fn replanned(&mut self) {
        self.finished = true;
    }

    fn emit(&self, state: ContextState) {
        if self.visible {
            self.sink
                .emit(ActivityFrame::ContextProgress(ContextProgress {
                    generation: self.generation,
                    state,
                }));
        }
    }
}

impl Drop for Notifications<'_> {
    fn drop(&mut self) {
        if self.started && !self.finished {
            self.emit(ContextState::Interrupted);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::Frames;

    fn task() -> Compaction {
        Compaction {
            identity: af_context::Identity {
                scope: "private-branch".into(),
                model: "model".into(),
                pinned: "pinned".into(),
            },
            expected_generation: 4,
            prior_digest: String::new(),
            prior_summary: None,
            groups: Vec::new(),
            output_tokens: 1,
        }
    }

    #[test]
    fn dropped_root_summary_reports_interruption_but_unstarted_and_child_work_remain_silent() {
        let frames = Frames::default();
        let sink = frames.sink();
        for visible in [true, false] {
            let mut notices = Notifications::new(&sink, &task(), visible);
            notices.observe(Progress::Read(64));
            if visible {
                assert!(
                    frames.taken().is_empty(),
                    "history reads carry no user notice"
                );
            }
            notices.observe(Progress::Summarizing);
        }
        drop(Notifications::new(&sink, &task(), true));
        assert_eq!(
            frames.taken(),
            vec![
                ActivityFrame::ContextProgress(ContextProgress {
                    generation: 5,
                    state: ContextState::Summarizing
                }),
                ActivityFrame::ContextProgress(ContextProgress {
                    generation: 5,
                    state: ContextState::Interrupted
                }),
            ]
        );
    }
}
