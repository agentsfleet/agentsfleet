//! End-to-end verification of `M266_003` Dimension 4.1:
//! - Cold PR startup with host `gix` OID verify and streaming `fs/import_stream`
//! - Format v2 AES-256-GCM packed 4 MiB bundles separating `required` vs `build_cache`
//! - Fresh-sandbox zero-spool streaming restore on a replacement runner
//! - Clean moved-head (`H1 -> H2`) checkout with restored conversation history and notice
//! - Retention + orphan collection + batch S3 `DeleteObjects` garbage collection.
#![expect(
    clippy::expect_used,
    reason = "test suite: unmet end-to-end invariants must fail loudly"
)]

mod gc;
pub(crate) mod guest_engine;
mod repo;
mod runner;
pub(crate) mod s3_server;
pub(crate) mod seed;
mod verify;

use af_core::id::Uuid7;
use afd_fleet::durable_task::DurableTaskControl;
use afd_fleet::test_util::github::{Server as GithubServer, script_head_check, script_head_moved};
use agentsfleetd::preflight::{CHECKPOINT_STORAGE_KNOB, PLATFORM_ADMIN_WORKSPACE_KNOB};
use agentsfleetd::supervisor::Supervisor;

use self::gc::{control_task, run_batch_gc};
use self::repo::{FLEET, PrRepo, UPSTREAM_H2_CONTENT};
use self::runner::{ObservingLoop, reader_model, start_runner, writer_model};
use self::s3_server::S3Server;
use self::seed::{installation_id, seed_s3_custody};
use self::verify::{
    assert_format_v2_packed_and_encrypted, assert_zero_tar_spools, wait_for_blocked_generation,
};
use crate::e2e::{Scenario, unique_ids};
use crate::e2e_runner_tasks::{
    configure_runner, register_replacement_runner, seed_ready_task_on, settle_initial_turn,
};
use crate::fake_model::Asked;

pub(super) const PROPOSE_CHANGE: &str = "propose_change";
pub(super) const ALPHA_PATH: &str = "linkwarden/src/alpha.rs";
pub(super) const BETA_PATH: &str = "linkwarden/src/beta.rs";
pub(super) const GAMMA_PATH: &str = "linkwarden/src/gamma.rs";
pub(super) const CACHE_PATH: &str = "linkwarden/target/debug/cache.bin";
const H2_CHECKOUT_PATH: &str = "linkwarden/UPSTREAM_H2.txt";

pub(super) const ALPHA_CONTENT: &str =
    "pub const ALPHA_TOKEN: &str = \"packed-cas-alpha-sentinel\";\n";
pub(super) const BETA_CONTENT: &str =
    "pub const BETA_TOKEN: &str = \"packed-cas-beta-sentinel\";\n";
pub(super) const GAMMA_CONTENT: &str =
    "pub const GAMMA_TOKEN: &str = \"packed-cas-gamma-sentinel\";\n";
pub(super) const CACHE_CONTENT: &str = "build-cache-artifact-sentinel-payload\n";

async fn boot_scene(
    supervisor: &mut Supervisor,
    github: &GithubServer,
    s3: &S3Server,
) -> (Scenario, Uuid7) {
    let admin = unique_ids().0;
    let storage_json = S3Server::storage_knob_json();
    let client = s3
        .pin(github.pin(afd_identity::direct(agentsfleetd::serve::CLIENT_TIMEOUT)))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .expect("combined GitHub + S3 pinned client");
    let knobs = [
        (PLATFORM_ADMIN_WORKSPACE_KNOB, admin.as_str()),
        (CHECKPOINT_STORAGE_KNOB, storage_json.as_str()),
    ];
    let scene =
        crate::definition_install::install_publishing(supervisor, FLEET, &knobs, client).await;
    seed_s3_custody(&scene, &admin).await;
    settle_initial_turn(&scene).await;
    configure_runner(&scene, &scene.runner_id, 2, None).await;
    (scene, admin)
}

fn assert_tool_results_contain(asked: &[Asked], expected: &[&str], label: &str) {
    let results: Vec<&str> = asked
        .iter()
        .filter(|ask| ask.tools.iter().any(|tool| tool == PROPOSE_CHANGE))
        .flat_map(|ask| ask.results.iter().map(String::as_str))
        .collect();
    for needle in expected {
        assert!(
            results.iter().any(|res| res.contains(needle)),
            "{label}: file_read tool results missing {needle:?}, saw: {results:?}"
        );
    }
}

fn assert_moved_head_prompt(asked: &[Asked], h2_head: &str) {
    let task_asks: Vec<_> = asked
        .iter()
        .filter(|ask| ask.tools.iter().any(|tool| tool == PROPOSE_CHANGE))
        .collect();
    assert!(!task_asks.is_empty(), "run 3 asked the model at least once");
    let ask = task_asks.first().expect("run 3 first model ask");
    let notice = format!("The pull request head moved to commit {h2_head}");
    assert!(
        ask.user.iter().any(|text| text.contains(&notice)),
        "run 3 prompt carries moved-head notice {notice:?}, saw: {:?}",
        ask.user
    );
    assert!(
        ask.results
            .iter()
            .any(|res| res.contains("packed-cas-alpha-sentinel")),
        "run 3 restored prior conversation history across moved-head checkout"
    );
}

async fn run_cold_save(
    scene: &Scenario,
    task: &Uuid7,
    repo: &PrRepo,
    github: &GithubServer,
    s3: &S3Server,
) {
    script_head_check(github, &repo.h1.head);
    let agent = ObservingLoop::over(writer_model());
    let host = start_runner(scene, &scene.token, repo, s3, agent);
    wait_for_blocked_generation(scene, task, 1, github).await;
    let _home = host.stop().await;
    assert_format_v2_packed_and_encrypted(
        scene,
        task,
        s3,
        &[ALPHA_PATH, BETA_PATH, GAMMA_PATH],
        CACHE_PATH,
        &[ALPHA_CONTENT, BETA_CONTENT, GAMMA_CONTENT, CACHE_CONTENT],
    )
    .await;
    assert!(
        s3.put_count() >= 1,
        "run 1 uploaded encrypted objects to S3"
    );
}

async fn run_streaming_restore(
    scene: &Scenario,
    task: &Uuid7,
    admin: &Uuid7,
    token: &str,
    repo: &PrRepo,
    github: &GithubServer,
    s3: &S3Server,
) {
    script_head_check(github, &repo.h1.head);
    let (model, transcript) = reader_model(&[ALPHA_PATH, BETA_PATH, GAMMA_PATH, CACHE_PATH]);
    let agent = ObservingLoop::over(model);
    let host = start_runner(scene, token, repo, s3, agent);
    control_task(scene, task, admin, s3, DurableTaskControl::Resume).await;
    wait_for_blocked_generation(scene, task, 2, github).await;
    let home = host.stop().await;
    assert!(
        s3.get_count() >= 1,
        "run 2 downloaded packed bundles from S3"
    );
    assert_zero_tar_spools(home.path());
    assert_tool_results_contain(
        &transcript.asked(),
        &[
            "packed-cas-alpha-sentinel",
            "packed-cas-beta-sentinel",
            "packed-cas-gamma-sentinel",
            "build-cache-artifact-sentinel-payload",
        ],
        "run 2 streaming restore",
    );
}

async fn run_moved_head_recovery(
    scene: &Scenario,
    task: &Uuid7,
    admin: &Uuid7,
    token: &str,
    repo: &PrRepo,
    github: &GithubServer,
    s3: &S3Server,
) {
    let h2 = repo.advance_to_h2();
    script_head_moved(github, &h2.head, &h2.tree);
    let (model, transcript) = reader_model(&[H2_CHECKOUT_PATH]);
    let agent = ObservingLoop::over(model);
    let host = start_runner(scene, token, repo, s3, agent);
    control_task(scene, task, admin, s3, DurableTaskControl::Resume).await;
    wait_for_blocked_generation(scene, task, 3, github).await;
    let home = host.stop().await;
    assert_zero_tar_spools(home.path());
    let asks = transcript.asked();
    assert_moved_head_prompt(&asks, &h2.head);
    assert_tool_results_contain(&asks, &[UPSTREAM_H2_CONTENT.trim()], "run 3 moved-head H2");
}

// Value: protects=cold PR host-OID checkout, format v2 AES-256-GCM 4 MiB packed
// bundles separating required vs build_cache, zero-spool fs/import_stream restore
// across hosts, clean H1->H2 moved-head recovery with restored history, and batch
// S3 DeleteObjects GC; fails_when=bundles leak plaintext or collapse tiers, restore
// writes host tar spools or drops file bytes, moved-head drops history or fails to
// check out H2, or GC leaves orphaned objects in S3; why_new=M266_003 Dimension 4.1
// full-stack proof across daemon, Postgres, NATS, S3, runner, and real afg_agent;
// seam=booted agentsfleetd + afr_supervisor + real afg_agent over live Postgres/NATS/HTTPS S3.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_integration_e2e_packed_cas_streaming_restore_and_moved_head() {
    let s3 = S3Server::start().await;
    let github = GithubServer::bearing(crate::definition_install::MINTED_TOKEN, Vec::new()).await;
    let repo = PrRepo::create();
    let mut supervisor = Supervisor::new();
    let (scene, admin) = boot_scene(&mut supervisor, &github, &s3).await;
    let installation = installation_id(&scene).await;
    let task = seed_ready_task_on(
        &scene,
        FLEET,
        &repo.target_json(installation),
        "run packed cas task",
    )
    .await;

    run_cold_save(&scene, &task, &repo, &github, &s3).await;
    let (_repl_id, repl_token) =
        register_replacement_runner(&scene, "packed-cas-replacement").await;
    run_streaming_restore(&scene, &task, &admin, &repl_token, &repo, &github, &s3).await;
    run_moved_head_recovery(&scene, &task, &admin, &repl_token, &repo, &github, &s3).await;

    // Stop supervised background workers before manual GC so the live
    // wake-driven checkpoint_maintenance task does not collect the cancelled
    // task generations ahead of `run_batch_gc`'s deterministic pass.
    supervisor.shutdown().await;
    control_task(&scene, &task, &admin, &s3, DurableTaskControl::Cancel).await;
    run_batch_gc(&scene, &task, &admin, &s3).await;

    github.finish().await;
    s3.finish().await;
    scene.cleanup().await;
}
