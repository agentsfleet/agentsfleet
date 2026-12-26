//! The census ceilings admit the label sets this build actually writes.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use crate::metrics::declared::{
    bus, database, durable_task, fleet, http, library, mcp, memory, outbound, scheduler,
};
use crate::metrics::label::bus as bus_labels;
use crate::metrics::label::database as database_labels;
use crate::metrics::label::durable_task as durable_task_labels;
use crate::metrics::label::fleet as fleet_labels;
use crate::metrics::label::http as http_labels;
use crate::metrics::label::library as library_labels;
use crate::metrics::label::mcp as mcp_labels;
use crate::metrics::label::memory as memory_labels;
use crate::metrics::label::outbound as outbound_labels;
use crate::metrics::label::scheduler as scheduler_labels;
use crate::metrics::label::subagent as subagent_labels;
use crate::metrics::registry::{Policy, Registry};

/// Where a sent message went, and the folds a live run was assigned and settled.
fn fold_products() -> [(&'static str, usize); 2] {
    [
        (
            fleet::STEER_DISPOSITIONS_TOTAL.wire_name(),
            fleet_labels::SteerPlaced::ALL.len(),
        ),
        (
            fleet::RUN_FOLDS_TOTAL.wire_name(),
            fleet_labels::FoldOutcome::ALL.len(),
        ),
    ]
}

/// Each labelled family and the number of series its closed sets can produce.
///
/// Written out rather than derived, because the pairing IS the claim: which
/// label sets a family carries is a fact about the producer, and a table that
/// derived it from the census would only be checking the census against
/// itself.
fn label_products() -> Vec<(&'static str, usize)> {
    let mut products = pool_schedule_products();
    products.extend(fold_products());
    products.extend(stream_products());
    products.extend(transport_products());
    products.extend(durable_task_products());
    products.extend(http_products());
    products.extend(fleet_products());
    products.extend(library_products());
    products.extend(memory_and_mcp_products());
    products
}

/// The bus and outbound transport families.
fn transport_products() -> [(&'static str, usize); 2] {
    [
        (bus::GAPS.wire_name(), bus_labels::GapCause::ALL.len()),
        (
            outbound::CLAIMS.wire_name(),
            outbound_labels::ClaimVia::ALL.len(),
        ),
    ]
}

fn stream_products() -> [(&'static str, usize); 9] {
    let attempts =
        fleet_labels::StreamTransport::ALL.len() * fleet_labels::StreamOutcome::ALL.len();
    [
        (fleet::RUNNER_STREAM_CONNECT_TOTAL.wire_name(), attempts),
        (
            fleet::RUNNER_STREAM_TLS_HANDSHAKES_TOTAL.wire_name(),
            fleet_labels::StreamTransport::ALL.len()
                * fleet_labels::StreamPeer::ALL.len()
                * fleet_labels::StreamKeyExchange::ALL.len()
                * fleet_labels::StreamTlsOutcome::ALL.len(),
        ),
        (fleet::RUNNER_STREAM_CONNECT_SECONDS.wire_name(), attempts),
        (
            fleet::RUNNER_STREAM_OPERATION_SECONDS.wire_name(),
            fleet_labels::StreamStage::ALL.len() * fleet_labels::StreamOutcome::ALL.len(),
        ),
        (
            fleet::RUNNER_STREAM_FALLBACK_TOTAL.wire_name(),
            fleet_labels::StreamFallback::ALL.len(),
        ),
        (
            fleet::RUNNER_STREAM_TIMEOUTS_TOTAL.wire_name(),
            fleet_labels::StreamStage::ALL.len(),
        ),
        (
            fleet::FLEET_READY_WAKE_QUEUE_EVENTS_TOTAL.wire_name(),
            fleet_labels::WakeQueueOutcome::ALL.len(),
        ),
        (
            fleet::RUNNER_STREAM_NATIVE_RTT_SECONDS.wire_name(),
            fleet_labels::StreamTransport::ALL.len(),
        ),
        (
            fleet::RUNNER_STREAM_NATIVE_PACKETS_TOTAL.wire_name(),
            fleet_labels::StreamPacket::ALL.len(),
        ),
    ]
}

fn pool_schedule_products() -> Vec<(&'static str, usize)> {
    vec![
        (
            scheduler::CALLBACKS.wire_name(),
            scheduler_labels::FireOutcome::ALL.len(),
        ),
        (
            scheduler::FIRES.wire_name(),
            scheduler_labels::FireOutcome::ALL.len(),
        ),
        (
            scheduler::CALLBACK_DURATION.wire_name(),
            scheduler_labels::FireOutcome::ALL.len(),
        ),
        (scheduler::DISPATCH_LAG.wire_name(), 1),
        (
            scheduler::SYNCS.wire_name(),
            scheduler_labels::SyncOutcome::ALL.len(),
        ),
        (
            scheduler::TIMERS_FIRED.wire_name(),
            scheduler_labels::TimerType::ALL.len() * scheduler_labels::TimerOutcome::ALL.len(),
        ),
        (
            scheduler::TIMERS_FIRE_LAG.wire_name(),
            scheduler_labels::TimerType::ALL.len() * scheduler_labels::TimerExactTiming::ALL.len(),
        ),
        (
            database::POOL_CONNECTIONS.wire_name(),
            database_labels::PoolRole::ALL.len() * database_labels::PoolState::ALL.len(),
        ),
        (
            database::POOL_ACQUIRE_DURATION.wire_name(),
            database_labels::PoolRole::ALL.len() * database_labels::AcquireOutcome::ALL.len(),
        ),
        (
            database::POOL_CHECKOUT_PINGS_TOTAL.wire_name(),
            database_labels::PoolRole::ALL.len(),
        ),
    ]
}

/// No family declares a ceiling below the number of series it can write.
///
/// The failure this prevents is silent and total. A ceiling under the real
/// count does not drop the excess label VALUES — the SDK folds them into
/// `otel.metric.overflow`, which `crate::runner` documents as a backstop that
/// must never fire, and the dashboard keeps drawing a line that is now the
/// wrong one. It was under the real count for six families until this test
/// existed.
#[test]
fn every_declared_ceiling_admits_its_label_product() {
    let registry = Registry::declared().expect("the compiled-in census reads");
    for (name, product) in label_products() {
        let family = registry
            .family(name)
            .expect("every family named here is declared");
        let Policy::Fixed { max_series } = family.policy else {
            unreachable!("`{name}` carries closed labels and no fixed ceiling");
        };
        assert!(
            max_series >= product,
            "the census admits {max_series} series for `{name}`, whose closed \
             label sets can write {product}"
        );
    }
}

fn durable_task_products() -> [(&'static str, usize); 2] {
    [
        (
            durable_task::DURABLE_TASK_OPERATIONS_TOTAL.wire_name(),
            durable_task_labels::DurableTaskOperation::ALL.len()
                * durable_task_labels::DurableTaskOutcome::ALL.len(),
        ),
        (
            durable_task::DURABLE_TASK_OPERATION_SECONDS.wire_name(),
            durable_task_labels::DurableTaskOperation::ALL.len()
                * durable_task_labels::DurableTaskOutcome::ALL.len(),
        ),
    ]
}

fn http_products() -> [(&'static str, usize); 2] {
    [
        (
            http::OTLP_ENTRIES_DISCARDED_TOTAL.wire_name(),
            http_labels::Signal::ALL.len() * http_labels::DiscardReason::ALL.len(),
        ),
        (
            http::OTEL_ATTRIBUTE_OMITTED_TOTAL.wire_name(),
            http_labels::OmittedAttribute::ALL.len() * http_labels::OmissionReason::ALL.len(),
        ),
    ]
}

fn fleet_products() -> [(&'static str, usize); 12] {
    [
        (
            fleet::CONNECTION_REAPS_TOTAL.wire_name(),
            fleet_labels::ConnectionReapOutcome::ALL.len()
                * fleet_labels::AttemptsBucket::ALL.len(),
        ),
        (
            fleet::SUBAGENTS_INVOKED_TOTAL.wire_name(),
            subagent_labels::SubagentWorkspaceMode::ALL.len()
                * subagent_labels::SubagentDepth::ALL.len()
                * subagent_labels::SubagentInvokeOutcome::ALL.len(),
        ),
        (
            fleet::SUBAGENT_MESSAGES_TOTAL.wire_name(),
            subagent_labels::SubagentMessageDirection::ALL.len(),
        ),
        (
            fleet::RUNNER_CORDON_CHANGES_TOTAL.wire_name(),
            fleet_labels::CordonChange::ALL.len(),
        ),
        (
            fleet::RUN_CACHE_LOOKUPS_TOTAL.wire_name(),
            fleet_labels::RunCache::ALL.len() * fleet_labels::CacheOutcome::ALL.len(),
        ),
        (
            fleet::SIGNUP_FAILED_TOTAL.wire_name(),
            fleet_labels::SignupFailure::ALL.len(),
        ),
        (
            fleet::TURNS_TOTAL.wire_name(),
            fleet_labels::IncomingTurnOutcome::ALL.len(),
        ),
        (
            fleet::FLEET_RUNS_STARTED_TOTAL.wire_name(),
            fleet_labels::RunStart::ALL.len(),
        ),
        (
            fleet::FLEET_DELIVERY_STAGE_SECONDS.wire_name(),
            fleet_labels::DeliveryStage::ALL.len() * fleet_labels::DeliveryLane::ALL.len(),
        ),
        (
            fleet::RUNNER_REPORT_ANSWERS_TOTAL.wire_name(),
            fleet_labels::ReportAnswer::ALL.len(),
        ),
        (
            fleet::RUN_HISTORY_CUTS_TOTAL.wire_name(),
            fleet_labels::HistoryCut::ALL.len(),
        ),
        (
            fleet::RUN_PARKED_ASSIGNMENTS_TOTAL.wire_name(),
            fleet_labels::ParkedAssignment::ALL.len(),
        ),
    ]
}

fn library_products() -> [(&'static str, usize); 5] {
    [
        (
            library::LIBRARY_STAGE_DURATION_SECONDS_TOTAL.wire_name(),
            library_labels::Surface::ALL.len() * library_labels::Stage::ALL.len(),
        ),
        (
            library::LIBRARY_STAGE_OBSERVATIONS_TOTAL.wire_name(),
            library_labels::Surface::ALL.len() * library_labels::Stage::ALL.len(),
        ),
        (
            library::LIBRARY_READ_OUTCOME_TOTAL.wire_name(),
            library_labels::Surface::ALL.len() * library_labels::ReadOutcome::ALL.len(),
        ),
        (
            library::LIBRARY_PAYLOAD_BYTES_TOTAL.wire_name(),
            library_labels::Surface::ALL.len(),
        ),
        (
            library::LIBRARY_RESULTS_TOTAL.wire_name(),
            library_labels::Surface::ALL.len(),
        ),
    ]
}

fn memory_and_mcp_products() -> [(&'static str, usize); 4] {
    let memory_series =
        memory_labels::MemoryBackendKind::ALL.len() * memory_labels::MemoryOpOutcome::ALL.len();
    let mcp_series = mcp_labels::McpOutcome::ALL.len();
    [
        (memory::MEMORY_SEARCH_MS.wire_name(), memory_series),
        (memory::MEMORY_INGEST_MS.wire_name(), memory_series),
        (
            memory::MEMORY_BACKEND_DEGRADED_TOTAL.wire_name(),
            memory_labels::MemoryOperation::ALL.len()
                * memory_labels::HttpStatusClass::ALL.len()
                * memory_labels::MemoryProviderCode::ALL.len(),
        ),
        (mcp::MCP_PROBE_MS.wire_name(), mcp_series),
    ]
}

/// Each stored thread type names its own lane, so a series never holds
/// another lane's turns.
#[test]
fn every_thread_type_names_its_own_lane() {
    for lane in fleet_labels::DeliveryLane::ALL {
        assert_eq!(fleet_labels::DeliveryLane::of(lane.as_str()), *lane);
    }
}

/// A status outside both ranges, or none, is not the provider's refusal.
#[test]
fn a_status_names_its_class_at_both_ends_of_each_range() {
    use memory_labels::HttpStatusClass::{self, Client, None as Neither, Server};
    for (status, class) in [
        (Some(400), Client),
        (Some(499), Client),
        (Some(500), Server),
        (Some(599), Server),
        (Some(399), Neither),
        (Some(600), Neither),
        (None, Neither),
    ] {
        assert_eq!(HttpStatusClass::of(status), class, "{status:?}");
    }
}
