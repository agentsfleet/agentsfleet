//! No closed set spells two of its members alike.

/// Every closed set this build declares, with the spellings it can write.
///
/// Named one by one on purpose: a set added to the module and not to this list
/// is a set nothing grades, and deriving the list would only compare the
/// module with itself.
macro_rules! closed_set {
    ($path:path) => {{
        use $path as Set;
        (
            stringify!($path),
            Set::ALL.iter().map(|member| member.as_str()).collect(),
        )
    }};
}

fn core_closed_sets() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        closed_set!(crate::metrics::label::bus::GapCause),
        closed_set!(crate::metrics::label::outbound::ClaimVia),
        closed_set!(crate::metrics::label::fleet::StreamPacket),
        closed_set!(crate::metrics::label::fleet::StreamTransport),
        closed_set!(crate::metrics::label::fleet::StreamOutcome),
        closed_set!(crate::metrics::label::fleet::StreamStage),
        closed_set!(crate::metrics::label::fleet::StreamFallback),
        closed_set!(crate::metrics::label::fleet::WakeQueueOutcome),
        closed_set!(crate::metrics::label::durable_task::DurableTaskOperation),
        closed_set!(crate::metrics::label::durable_task::DurableTaskOutcome),
        closed_set!(crate::metrics::label::database::PoolRole),
        closed_set!(crate::metrics::label::database::PoolState),
        closed_set!(crate::metrics::label::database::AcquireOutcome),
        closed_set!(crate::metrics::label::models::CallOutcome),
        closed_set!(crate::metrics::label::scheduler::FireOutcome),
        closed_set!(crate::metrics::label::scheduler::SyncOutcome),
        closed_set!(crate::metrics::label::scheduler::TimerType),
        closed_set!(crate::metrics::label::scheduler::TimerOutcome),
        closed_set!(crate::metrics::label::scheduler::TimerExactTiming),
        closed_set!(crate::metrics::label::http::RequestMethod),
        closed_set!(crate::metrics::label::http::ResponseClass),
        closed_set!(crate::metrics::label::cost::TokenType),
        closed_set!(crate::metrics::label::cost::ErrorType),
    ]
}

fn runtime_closed_sets() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        closed_set!(crate::metrics::label::fleet::SignupFailure),
        closed_set!(crate::metrics::label::fleet::HistoryCut),
        closed_set!(crate::metrics::label::fleet::ParkedAssignment),
        closed_set!(crate::metrics::label::fleet::RunCache),
        closed_set!(crate::metrics::label::fleet::CacheOutcome),
        closed_set!(crate::metrics::label::fleet::IncomingTurnOutcome),
        closed_set!(crate::metrics::label::fleet::RunnerRun),
        closed_set!(crate::metrics::label::http::Signal),
        closed_set!(crate::metrics::label::http::DiscardReason),
        closed_set!(crate::metrics::label::http::OmittedAttribute),
        closed_set!(crate::metrics::label::http::OmissionReason),
        closed_set!(crate::metrics::label::library::Surface),
        closed_set!(crate::metrics::label::library::Stage),
        closed_set!(crate::metrics::label::library::ReadOutcome),
        closed_set!(crate::metrics::label::mcp::McpOutcome),
        closed_set!(crate::metrics::label::memory::MemoryBackendKind),
        closed_set!(crate::metrics::label::memory::MemoryOpOutcome),
        closed_set!(crate::metrics::label::memory::MemoryOperation),
        closed_set!(crate::metrics::label::memory::HttpStatusClass),
        closed_set!(crate::metrics::label::memory::MemoryProviderCode),
        closed_set!(crate::metrics::label::subagent::SubagentWorkspaceMode),
        closed_set!(crate::metrics::label::subagent::SubagentDepth),
        closed_set!(crate::metrics::label::subagent::SubagentInvokeOutcome),
        closed_set!(crate::metrics::label::subagent::SubagentMessageDirection),
    ]
}

fn every_closed_set() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut sets = core_closed_sets();
    sets.extend(runtime_closed_sets());
    sets
}

/// No closed set spells two of its members alike.
///
/// The ceiling test above multiplies `ALL.len()`, so a copy-pasted arm that
/// gives two variants one string understates nothing and still collapses two
/// series into one — two different outcomes drawn as a single line, with the
/// budget still reporting room for both.
#[test]
fn no_closed_set_spells_two_members_alike() {
    for (set, spellings) in every_closed_set() {
        let distinct: std::collections::BTreeSet<&str> = spellings.iter().copied().collect();
        assert_eq!(
            distinct.len(),
            spellings.len(),
            "`{set}` spells two of its {} members alike, which is one series \
             where the ceiling counts two",
            spellings.len()
        );
    }
}
