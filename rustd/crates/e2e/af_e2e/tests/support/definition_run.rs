//! One definition run: the Rust runner's real loop, over the hosted catalog, running
//! one event of a corpus fleet's scenario until the daemon has settled it.
//!
//! The loop's egress client is the HTTPS fake's routed one, so every
//! `http_request` leaves through the production guard, admission and TLS; the
//! model is a [`FakeModel`]. Each run gets its own runner, stopped once its
//! event settles, so a scenario that delivers two events reads two transcripts.
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use afr_engine::Engine as _;
use afr_engine_firecracker::test_util::KvmHost;
use afr_supervisor::config::{
    ENV_API_URL, ENV_RUNNER_TOKEN, ENV_STORAGE_HOME, ENV_STREAM_CA, ENV_STREAM_URL,
};
use tokio_util::sync::CancellationToken;

use crate::definition_install::MINTED_TOKEN;
use crate::definition_repair::GITHUB;
use crate::e2e::Scenario;
use crate::fake_model::{Asked, FakeModel};
use crate::https::{Seen, Upstream};
use crate::reads::event_column;

/// How long one run is given to run, run and settle its event.
const SETTLE_DEADLINE: Duration = Duration::from_secs(90);
/// How often the event row is read while waiting.
const SETTLE_POLL: Duration = Duration::from_millis(250);
/// The statuses an event ends in (`af_core::turn::status`).
const SETTLED: [&str; 5] = [
    "processed",
    "fleet_error",
    "gate_blocked",
    "waiting",
    "sleeping",
];

/// A settled event's answer, NULL when no run produced one.
const ANSWER: &str = "SELECT answer_text FROM loops.done_turns \
                      WHERE fleet_id = $1 AND id = $2 AND opened_at IS NOT NULL";

/// How one run's event ended.
#[derive(Debug)]
pub(crate) struct Settled {
    /// The event's final status.
    pub(crate) status: String,
    /// What the run answered, as the daemon stored it.
    pub(crate) answer: String,
    /// Whether the verified toolbox supplies Chromium and its sandbox helper.
    pub(crate) browser_installed: bool,
}

/// Runs `turn_id` of `run` through the real loop, the model answering as
/// `model` and every upstream as `upstream`, and stops the runner once the
/// event settles.
pub(crate) async fn run_event(
    scene: &Scenario,
    turn_id: &Uuid7,
    upstream: &Upstream,
    model: FakeModel,
) -> Settled {
    run_event_from(scene, turn_id, upstream, model, None).await
}

/// [`run_event`], the runner fetching the fleet's bound repositories from
/// `origin` (a `file://` URL ending in `/`) rather than from GitHub, when one
/// is given.
pub(crate) async fn run_event_from(
    scene: &Scenario,
    turn_id: &Uuid7,
    upstream: &Upstream,
    model: FakeModel,
    origin: Option<String>,
) -> Settled {
    let home = tempfile::tempdir().expect("a storage home");
    let shutdown = CancellationToken::new();
    let KvmHost {
        engine,
        probe,
        guard,
    } = crate::kvm_host::boot();
    let browser_installed = engine.has_browser();
    let mut runner = tokio::spawn(runner(
        scene,
        home.path(),
        (Box::new(engine), probe),
        upstream.network(),
        (model, origin),
        shutdown.clone(),
    ));
    // A runner that stops on its own before the event settles failed to
    // boot or to run; that is the failure to report, not a 90 s silence.
    let status = tokio::select! {
        status = settled(scene, turn_id) => status,
        exited = &mut runner => {
            panic!("the runner stopped before event {turn_id} settled: {exited:?}")
        }
    };
    shutdown.cancel();
    runner
        .await
        .expect("the runner task joins")
        .expect("the runner stops cleanly on shutdown");
    guard.close().expect("the toolbox unmounts");
    let status = status
        .unwrap_or_else(|| panic!("event {turn_id} did not settle within {SETTLE_DEADLINE:?}"));
    let answer = answer_of(scene, turn_id).await.unwrap_or_default();
    Settled {
        status,
        answer,
        browser_installed,
    }
}

/// What the run answered, or `None` for an event that ended without a run.
async fn answer_of(scene: &Scenario, turn_id: &Uuid7) -> Option<String> {
    let mut connection = scene
        .booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query_scalar(ANSWER)
        .bind(&scene.fleet)
        .bind(turn_id)
        .fetch_one(&mut *connection)
        .await
        .expect("the settled event's row reads")
}

/// The event's status once it settles, or `None` past the deadline.
pub(crate) async fn settled(scene: &Scenario, turn_id: &Uuid7) -> Option<String> {
    let deadline = tokio::time::Instant::now() + SETTLE_DEADLINE;
    while tokio::time::Instant::now() < deadline {
        let status = event_column(scene, turn_id, "status").await;
        if status
            .as_deref()
            .is_some_and(|seen| SETTLED.contains(&seen))
        {
            return status;
        }
        tokio::time::sleep(SETTLE_POLL).await;
    }
    None
}

/// The Rust runner's supervisor, pointed at the scenario's daemon, building
/// its sandboxes with `engine` on the host `probe` measured, hosting the real
/// loop over `model`, and fetching from `origin` when one is given.
pub(crate) fn runner(
    scene: &Scenario,
    home: &std::path::Path,
    (engine, probe): (Box<dyn afr_engine::Engine>, afr_engine::HostProbe),
    network: af_egress::Network,
    (model, origin): (FakeModel, Option<String>),
    shutdown: CancellationToken,
) -> impl Future<Output = afr_supervisor::Result<()>> + use<> {
    let home = home.to_string_lossy().into_owned();
    let stream_origin = format!(
        "https://localhost:{}",
        scene.booted.runner_stream_address.port()
    );
    let root = agentsfleetd::test_util::runner_stream::root_file()
        .to_string_lossy()
        .into_owned();
    let env = af_core::env::MapEnv::from_pairs([
        (ENV_API_URL, scene.base.as_str()),
        (ENV_STREAM_URL, stream_origin.as_str()),
        (ENV_STREAM_CA, root.as_str()),
        (ENV_RUNNER_TOKEN, scene.token.as_str()),
        (ENV_STORAGE_HOME, home.as_str()),
    ]);
    let (config, home) = afr_supervisor::boot(&env).expect("the scenario's env is valid");
    let agent = afr_agent::Loop::new(afr_tools::Catalog::hosted(Arc::new(network)), model);
    async move {
        let agent = Box::new(agent);
        match origin {
            Some(origin) => {
                afr_supervisor::run_fetching_from(
                    &config, home, engine, agent, probe, &origin, shutdown,
                )
                .await
            }
            None => afr_supervisor::run(&config, home, engine, agent, probe, shutdown).await,
        }
    }
}

/// Invariant 1, end to end: every GitHub request carried the token the daemon
/// minted, and no prompt or tool output the model read ever held it.
pub(crate) fn assert_token_stayed_on_the_wire(seen: &[Seen], asked: &[Asked]) {
    let bearer = format!("Bearer {MINTED_TOKEN}");
    for request in seen.iter().filter(|request| request.host == GITHUB) {
        let sent = request
            .headers
            .get("authorization")
            .and_then(|value| value.to_str().ok());
        assert_eq!(
            sent,
            Some(bearer.as_str()),
            "{} {}",
            request.method,
            request.path
        );
    }
    for turn in asked {
        assert!(
            !turn.instructions.contains(MINTED_TOKEN),
            "the prompt holds the token"
        );
        assert!(
            turn.results
                .iter()
                .all(|result| !result.contains(MINTED_TOKEN)),
            "a tool output holds the token"
        );
    }
}

/// The sorted offer for a fixture with image input, no decision profile, and no
/// Pushover connection (`notify` is offered only when Pushover is connected).
/// The caller supplies whether its fleet, assignment and toolbox admit a browser.
pub(crate) fn offered_catalog(browser: bool) -> Vec<&'static str> {
    let mut offered: Vec<&'static str> = (afr_tools::catalog::PUBLISHED.into_iter())
        .filter(|entry| !afr_tools::catalog::is_task_tool(entry.name()))
        .filter(|entry| browser || !afr_tools::catalog::is_browser_tool(entry.name()))
        .filter(|entry| entry.name() != afr_tools::catalog::NOTIFY.name())
        .map(afr_tools::Entry::name)
        .chain(guffbolt::tools::subagents::SUBAGENT_TOOLS)
        .collect();
    offered.sort_unstable();
    offered
}

/// The path of every `POST` the upstreams received, in arrival order.
pub(crate) fn posts(seen: &[Seen]) -> Vec<&str> {
    (seen.iter())
        .filter(|request| request.method == hyper::Method::POST)
        .map(|request| request.path.as_str())
        .collect()
}

/// The JSON body of the last request to `path`.
pub(crate) fn body_at(seen: &[Seen], path: &str) -> serde_json::Value {
    let request = (seen.iter().rev())
        .find(|request| request.path == path)
        .unwrap_or_else(|| panic!("a request reached {path}"));
    serde_json::from_str(&request.body).expect("the body is JSON")
}
