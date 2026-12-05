//! The one way a fake engine departs from a faithful one.

/// The one way a fake departs from a faithful engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flaw {
    /// None: it answers as a faithful engine.
    Faithful,
    /// It declares `Pause` and answers `Unsupported` for it.
    PauseUnsupported,
    /// The metadata address answers an allowlisted sandbox.
    MetadataAnswers,
    /// A restore leaves the old environment's process running.
    RestoreKeepsAProcess,
    /// A restore brings a saved file back one byte off.
    RestoreChangesAByte,
    /// A restore takes a snapshot from another kind of root.
    RestoreCrossesRoots,
    /// A restore refuses a snapshot another toolbox or guest agent build took.
    RestoreRefusesAnotherBuild,
    /// A restore brings back the plan the snapshot was taken under.
    RestoreBringsBackThePlan,
    /// It declares snapshots, and its sandbox offers none.
    SnapshotsNotOffered,
    /// Its sandbox offers snapshots it does not declare.
    SnapshotsNotDeclared,
    /// It has no memory cap, and refuses every grant as its capabilities
    /// state it would.
    NothingEnforced,
    /// It grants a process cap one short of the ask.
    GrantsLess,
    /// It refuses a grant its capabilities state it makes.
    RefusesWhatItStates,
    /// A kill that cannot prove the process tree empty.
    KillUnproven,
    /// The background process never starts.
    BackgroundWontStart,
    /// Its sandbox parks in a mode it does not declare.
    ParksWhatItDoesNotDeclare,
}
