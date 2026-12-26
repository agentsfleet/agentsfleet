//! A turn's delivery, timed: which stretch of it, and on which lane.

use crate::metrics::label::closed_set;

closed_set! {
    /// One measured boundary between event creation, the run, the first
    /// streamed chunk, the report and the event's completion.
    DeliveryStage {
        /// Producer event timestamp to durable run issue.
        EventToAssign => "event_to_assign",
        /// Run issue to the first stream frame received by the daemon.
        AssignToFirstChunk => "assign_to_first_chunk",
        /// Producer event timestamp to first stream frame received by the daemon.
        EventToFirstChunk => "event_to_first_chunk",
        /// Execution invocation to its first safe stream chunk, as the runner measured it.
        RunToFirstChunk => "run_to_first_chunk",
        /// Producer event timestamp to the `turn_complete` publish: the whole round trip.
        EventToComplete => "event_to_complete",
        /// Run issue to the report's arrival at the daemon.
        AssignToReport => "assign_to_report",
        /// The report's arrival to the `turn_complete` publish.
        ReportToComplete => "report_to_complete",
        /// The model's turns inside the run, as the runner measured them.
        Model => "model",
        /// The tools those turns called, as the runner measured them.
        Tools => "tools",
    }
}

closed_set! {
    /// Which lane a timed turn ran on, so a chat's percentiles never hold a
    /// durable task's minutes.
    DeliveryLane {
        /// The fleet's own thread: a person's message, a webhook or a schedule.
        Chat => af_core::lane::lane_type::CHAT,
        /// A durable task's thread.
        Task => af_core::lane::lane_type::TASK,
        /// A subagent's thread.
        Subagent => af_core::lane::lane_type::SUBAGENT,
    }
}

impl DeliveryLane {
    /// The lane a thread's stored type names: the fleet's own unless it is a
    /// task's or a subagent's.
    #[must_use]
    pub fn of(thread_type: &str) -> Self {
        match thread_type {
            af_core::lane::lane_type::TASK => Self::Task,
            af_core::lane::lane_type::SUBAGENT => Self::Subagent,
            _ => Self::Chat,
        }
    }
}
