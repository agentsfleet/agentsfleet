//! How a fake engine and its sandboxes are told to behave.

/// What a fake sandbox does when it is parked and when it is resumed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Parking {
    /// Parks and resumes.
    #[default]
    Works,
    /// Refuses the park, as a host without the cgroup freezer would; the
    /// engine destroys the sandbox.
    RefusesPark,
    /// Parks, then refuses the resume; the engine destroys the sandbox.
    RefusesResume,
    /// Parks and resumes, but its guest agent never answers again, as one that
    /// died while parked would.
    ResumesSilent,
    /// Parks and resumes, but its guest agent fails every listing after.
    ResumesBroken,
    /// Parks, then refuses the addresses its next run's hosts resolved
    /// to, as a kernel refusing the swap would.
    RefusesReallow,
    /// A detached tenant process prevents a live workspace snapshot.
    BusyTenant,
    /// An abandoned file worker has not finished its agent-side work.
    BusyAgent,
    /// Its guest agent cannot answer whether file work is idle, or how many
    /// forks its process cap refused.
    AgentUnproved,
    /// Its guest agent panics when asked whether file work is idle, as a bug
    /// in an engine would.
    AgentPanics,
    /// Its guest agent panics when a quiesce is released, after a save
    /// committed.
    ReleasePanics,
    /// It cannot answer whether a tenant process is still running.
    QuiescenceUnproved,
    /// Its processes ended after the run's calls, so it no longer reports
    /// running once they were served.
    Dead,
    /// The host ended it once it was built, as an overcommitted host's
    /// kernel ends a microVM's monitor: it reports ended before the run's
    /// first call.
    Lost,
    /// Its engine offers no park mode, so a finished run's sandbox is killed.
    Unoffered,
}

/// How the fake engine's every build ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Builds {
    /// It builds.
    #[default]
    Ready,
    /// It refuses, knowing it built nothing.
    Refused,
    /// It cannot tell what it built.
    Ambiguous,
}

/// How the fake engine's every sweep ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Sweeps {
    /// It sweeps.
    #[default]
    Served,
    /// It refuses, as an engine that cannot read its own state does.
    Refused,
}

/// How a fake sandbox's kill ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Kill {
    /// The tree empties.
    #[default]
    Settles,
    /// It cannot prove the tree empty, as one stuck in the kernel.
    Unsettles,
}
