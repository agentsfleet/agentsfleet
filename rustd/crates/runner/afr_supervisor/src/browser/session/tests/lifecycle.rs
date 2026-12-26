//! The run starts a browser on demand and reaps its process before capture.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a failed fixture step should fail the test"
)]

use af_core::test_util::trace::Capture;
use af_guest_wire::{Ending, Stream};
use afr_guest_client::{AgentSlot, AgentSource, Events, ProcessId, Spawn, Unavailable};
use afr_tools::sandbox::{ScriptedGuest, ScriptedProcess};
use bytes::Bytes;
use guffbolt::tools::browser::{Action, Browser};

use crate::browser::{Held, RunBrowser, guest};

use super::launch::{PORT, READY, assert_launches_chromium_over, process};
use super::{FIRST, Fixture, SECOND, Step, code, open_page, scripted_peer, snapshot, startup};

/// A Chromium that announces its address, then runs until it is killed.
fn ready() -> ScriptedProcess {
    ScriptedProcess::stays_open(READY).on_stderr()
}

/// The command that removes a profile folder, having removed it.
fn removed() -> ScriptedProcess {
    ScriptedProcess::exits("", 0)
}

fn browser<'a>(fixture: &'a Fixture, source: &'a dyn AgentSource) -> RunBrowser<'a> {
    RunBrowser::new(
        source,
        &fixture.resolver,
        &fixture.policy,
        &fixture.mint,
        "browser-test",
    )
}

fn assert_removes(asked: &Spawn, profile: &str) {
    assert_eq!(asked.argv(), ["rm", "-rf", "--", profile]);
}

#[tokio::test]
async fn artifact_capture_keeps_only_the_latest_image_and_consumes_it_once() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([ready()]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    let steps =
        startup()
            .into_iter()
            .chain(open_page(FIRST, "Page"))
            .chain(["Zmlyc3Q=", "c2Vjb25k"].map(|data| {
                Step::reply("Page.captureScreenshot", serde_json::json!({"data":data}))
                    .on_session(super::TAB)
            }));
    let (client, peer) = scripted_peer(steps);
    *fixture.guest.route.lock() = Some((PORT, client));
    browser.open(FIRST).await.unwrap();
    assert_eq!(browser.screenshot().await.unwrap().as_ref(), b"first");
    assert_eq!(browser.screenshot().await.unwrap().as_ref(), b"second");
    let debug = format!("{:?}", *browser.held.lock().await);
    assert!(debug.contains("has_capture: true"));
    assert!(!debug.contains("second"));
    assert_eq!(browser.capture().await.unwrap().as_ref(), b"second");
    assert!(browser.capture().await.is_none());
    assert!(browser.close().await);
    peer.await.unwrap();
}

/// Launches the fixture's first browser, reads two pages in it, and loses it.
async fn first_launch(fixture: &Fixture, browser: &RunBrowser<'_>) {
    let first = startup()
        .into_iter()
        .chain(open_page(FIRST, "First launch"))
        .chain(snapshot(FIRST, "Reading"))
        .chain(open_page(SECOND, "Same browser"))
        .chain([Step::disconnect("Page.captureScreenshot")]);
    let (client, first_peer) = scripted_peer(first);
    *fixture.guest.route.lock() = Some((PORT, client));

    let opened = browser.open(FIRST).await.unwrap();
    assert_eq!(opened.source.title.as_deref(), Some("First launch"));
    let requests = fixture.guest.processes.spawned();
    assert_eq!(requests.len(), 1);
    assert_launches_chromium_over(&requests[0], "/dev/shm/chromium-browser-test-1");
    let read = browser.act(Action::Read { find: None }).await.unwrap();
    assert_eq!(read.source.title.as_deref(), Some("Reading"));
    let opened = browser.open(SECOND).await.unwrap();
    assert_eq!(opened.source.url, SECOND);
    assert_eq!(fixture.guest.processes.spawned().len(), 1);
    let refused = browser.screenshot().await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    first_peer.await.unwrap();
}

#[tokio::test]
async fn starting_over_reaps_the_disconnected_browser_before_opening_another() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([ready(), removed(), ready(), removed()]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    first_launch(&fixture, &browser).await;

    let second = startup()
        .into_iter()
        .chain(open_page(FIRST, "Second launch"));
    let (client, second_peer) = scripted_peer(second);
    *fixture.guest.route.lock() = Some((PORT, client));
    let opened = browser.open(FIRST).await.unwrap();
    assert_eq!(opened.source.title.as_deref(), Some("Second launch"));
    let requests = fixture.guest.processes.spawned();
    assert_eq!(requests.len(), 3);
    assert_removes(&requests[1], "/dev/shm/chromium-browser-test-1");
    assert_launches_chromium_over(&requests[2], "/dev/shm/chromium-browser-test-2");
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(1)]);
    assert!(browser.close().await);
    assert_eq!(
        fixture.guest.processes.killed(),
        [ProcessId::new(1), ProcessId::new(3)]
    );
    assert!(browser.close().await);
    let requests = fixture.guest.processes.spawned();
    assert_eq!(requests.len(), 4);
    assert_removes(&requests[3], "/dev/shm/chromium-browser-test-2");
    second_peer.await.unwrap();
}

#[tokio::test]
async fn input_without_an_open_page_never_launches_the_browser() {
    let fixture = Fixture::new();
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    for action in [
        Action::Click {
            target: "old/e1".into(),
        },
        Action::Type {
            target: "old/e1".into(),
            text: "hello".into(),
            submit: false,
        },
    ] {
        let refusal = browser.act(action).await.unwrap_err();
        assert_eq!(refusal.code, code::STALE_REF);
        assert!(refusal.detail.contains("old/e1"));
    }
    let refused = browser.act(Action::Back).await.unwrap_err();
    assert_eq!(refused.code, code::INVALID_ARGUMENTS);
    let refused = browser.screenshot().await.unwrap_err();
    assert_eq!(refused.code, code::INVALID_ARGUMENTS);
    assert_eq!(refused.detail, "Open a page in the browser first.");
    let spawned = fixture.guest.processes.spawned();
    assert!(
        spawned.is_empty(),
        "a page-free operation launched a browser: {spawned:?}"
    );
    assert!(browser.close().await);
}

#[tokio::test]
async fn a_browser_without_a_guest_reports_that_the_sandbox_is_unavailable() {
    let fixture = Fixture::new();
    let slot = AgentSlot::unavailable(Unavailable::Prepare);
    let refused = browser(&fixture, &slot).open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The browser's sandbox is unavailable.");
}

#[tokio::test]
async fn an_unconfirmed_browser_launch_never_authorizes_capture_or_a_second_launch() {
    let capture = Capture::install();
    let fixture = Fixture::new();
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(
        refused.detail,
        "The browser could not start in this sandbox."
    );
    assert!(!browser.close().await);
    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(
        refused.detail,
        "The previous browser process has not exited."
    );
    assert_eq!(fixture.guest.processes.spawned().len(), 1);
    assert!(
        capture
            .events()
            .iter()
            .any(|event| event.field("code").is_some())
    );
}

#[tokio::test(start_paused = true)]
async fn a_launch_that_never_announces_a_port_times_out_and_is_reaped() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([ScriptedProcess::stays_open("")]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::TIMED_OUT);
    assert_eq!(refused.detail, "The browser did not become ready.");
    assert!(browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(1)]);
}

#[tokio::test]
async fn a_missing_process_ending_cannot_authorize_final_capture() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([ScriptedProcess::vanishes("")]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);
    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The browser closed before it was ready.");
    assert!(!browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(1)]);
}

/// A browser already launched, whose events a test feeds.
fn launched(events: Events) -> Held<'static> {
    Held {
        browser: Some(guest::Launched {
            process: process(events),
            profile: "/dev/shm/chromium-held".to_owned(),
        }),
        ..Held::default()
    }
}

#[tokio::test]
async fn an_interrupted_browser_launch_cannot_authorize_final_capture() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([ScriptedProcess::ends("", Ending::Interrupted)]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);

    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The browser closed before it was ready.");
    assert!(!browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(1)]);
}

#[tokio::test]
async fn cleanup_refuses_an_interrupted_process_ending() {
    let guest = ScriptedGuest::default();
    let (feed, events) = Events::channel();
    feed.end(Ending::Interrupted, false);
    let mut held = launched(events);
    assert!(!held.reap(&guest).await);
    assert!(held.browser.is_some());
    assert_eq!(guest.killed(), [ProcessId::new(1)]);
    assert!(
        guest.spawned().is_empty(),
        "a browser that may still write keeps its folder"
    );
}

#[tokio::test]
async fn cleanup_reads_past_stdout_until_it_receives_the_process_ending() {
    let guest = ScriptedGuest::default();
    let (feed, events) = Events::channel();
    feed.output(Stream::Stdout, Bytes::from_static(b"final output\n"));
    feed.end(Ending::Exited(0), false);
    let mut held = launched(events);
    assert!(held.reap(&guest).await);
    assert!(held.browser.is_none());
    assert_eq!(guest.killed(), [ProcessId::new(1)]);
}

// Value: protects=a closed browser gives the sandbox its memory back;
// fails_when=the folder is removed while a process of the browser still
// writes, which brings it back for good; seam=the reap over fed events;
// no_claim=that the guest says so only once every process is gone, which
// `afg_agent` proves.
#[tokio::test]
async fn the_profile_folder_is_removed_only_once_the_browser_has_ended() {
    let guest = ScriptedGuest::new([removed()]);
    let (feed, events) = Events::channel();
    let mut held = launched(events);
    let mut reaping = Box::pin(held.reap(&guest));

    assert!(futures_util::poll!(&mut reaping).is_pending());
    feed.output(Stream::Stderr, Bytes::from_static(b"shutting down\n"));
    assert!(futures_util::poll!(&mut reaping).is_pending());
    assert_eq!(guest.killed(), [ProcessId::new(1)]);
    assert!(guest.spawned().is_empty(), "it has not ended yet");

    feed.end(Ending::Signaled(9), false);
    assert!(reaping.await);
    let asked = guest.spawned();
    assert_eq!(asked.len(), 1);
    assert_removes(&asked[0], "/dev/shm/chromium-held");
}

#[tokio::test]
async fn an_early_confirmed_exit_still_authorizes_final_capture_and_relaunch() {
    let mut fixture = Fixture::new();
    fixture.guest.processes = ScriptedGuest::new([
        ScriptedProcess::exits("", 133),
        removed(),
        ready(),
        removed(),
    ]);
    let slot = AgentSlot::ready(&fixture.guest);
    let browser = browser(&fixture, &slot);

    let refused = browser.open(FIRST).await.unwrap_err();
    assert_eq!(refused.code, code::BROWSER_UNAVAILABLE);
    assert_eq!(refused.detail, "The browser closed before it was ready.");
    assert!(browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), []);
    assert_removes(
        &fixture.guest.processes.spawned()[1],
        "/dev/shm/chromium-browser-test-1",
    );

    let (client, server) =
        scripted_peer(startup().into_iter().chain(open_page(FIRST, "Recovered")));
    *fixture.guest.route.lock() = Some((PORT, client));
    let opened = browser.open(FIRST).await.unwrap();
    assert_eq!(opened.source.title.as_deref(), Some("Recovered"));
    assert!(browser.close().await);
    assert_eq!(fixture.guest.processes.killed(), [ProcessId::new(3)]);
    server.await.unwrap();
}
