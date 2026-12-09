//! Closed label sets for cross-turn async subagent counters.

use crate::metrics::label::closed_set;

closed_set! {
    /// Workspace isolation mode chosen for a spawned subagent.
    SubagentWorkspaceMode {
        /// Clones the parent's committed checkpoint read-only.
        Inherit => "inherit",
        /// Clones onto a child branch and hands back a diff overlay on settle.
        Share => "share",
        /// Keeps an independent branch and checkpoint lineage.
        Branch => "branch",
    }
}

closed_set! {
    /// Bounded nesting depth of a spawned subagent (maximum depth is 2).
    SubagentDepth {
        /// Direct child of a root chat or durable-task lane.
        One => "1",
        /// Grandchild spawned by a depth-1 subagent.
        Two => "2",
    }
}

impl SubagentDepth {
    /// Converts a positive numeric depth (`1` or `2+`) into its bounded label.
    #[must_use]
    pub const fn from_depth(depth: u8) -> Self {
        if depth <= 1 { Self::One } else { Self::Two }
    }
}

closed_set! {
    /// Outcome of an `invoke_subagent` admission request.
    SubagentInvokeOutcome {
        /// Child lane opened and queued for scheduling.
        Spawned => "spawned",
        /// Refused because depth or concurrent-open cap was reached.
        CapReached => "cap_reached",
        /// Refused because the request exceeded the parent's execution policy.
        PrivilegeDenied => "privilege_denied",
    }
}

closed_set! {
    /// Direction of an admitted cross-lane subagent message.
    SubagentMessageDirection {
        /// Parent lane sent a message down to a descendant lane.
        ParentToChild => "parent_to_child",
        /// Child lane sent a message or settlement report up to its parent.
        ChildToParent => "child_to_parent",
        /// Sibling or cousin subagent sent a message across the same tree.
        Peer => "peer",
    }
}
