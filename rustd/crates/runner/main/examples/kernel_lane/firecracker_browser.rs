//! The way the browser tools take on a real microVM: Chromium started by the
//! guest agent, its address read from its standard error, and its `DevTools`
//! server on the guest's own `127.0.0.1` answering the host over vsock.

use std::time::Duration;

use af_guest_wire::{BROWSER_EXECUTABLE, BROWSER_SANDBOX_HELPER, Stream};
use afr_engine::{Engine as _, Limits, Network};
use afr_guest_client::{GuestAgent, Process, ProcessEvent, Spawn};
use libtest_mimic::Failed;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::lane::{Lane, id_of, spec};
use crate::run::{expect, run, runtime, shell, within};

/// Where the browser keeps its profile, a folder nothing made before it.
const PROFILE: &str = "/dev/shm/chromium-trial";
/// What it says before the port of its address.
const ANNOUNCED: &str = "DevTools listening on ws://127.0.0.1:";
/// The plainest question its `DevTools` server answers.
const VERSION: &[u8] = b"GET /json/version HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
/// The field of its answer that names the address the browser tools open.
const ADDRESS: &str = "webSocketDebuggerUrl";
/// How long the browser may take to say where it listens, and to answer.
const READY_WITHIN: Duration = Duration::from_secs(30);

/// The host reaches a browser that listens inside the guest alone, and once
/// it has ended its profile folder is removed for good.
pub(crate) fn browser_answers_the_host(lane: &Lane) -> Result<(), Failed> {
    let id = id_of("browser-loopback");
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let limits = Limits::default();
        let sandbox = engine
            .prepare(spec(&engine, &id, limits, Network::Isolated)?)
            .await?;
        within(sandbox, async |sandbox| {
            let agent = sandbox.agent();
            let mut browser = agent.spawn(&chromium()).await?;
            let port = tokio::time::timeout(READY_WITHIN, announced(&mut browser)).await??;
            let answer = tokio::time::timeout(READY_WITHIN, version(agent, port)).await??;
            expect(
                answer.contains(ADDRESS),
                format!("the browser answers the host, got {answer:?}"),
            )?;
            agent.kill(browser.id).await?;
            browser.ended(|_stream, _said| {}).await;
            let gone = format!("rm -rf -- {PROFILE}; sleep 1; ls -d {PROFILE} 2>/dev/null; true");
            let left = run(agent, shell(&gone)).await?.output;
            expect(
                left.trim().is_empty(),
                format!("no process brings the profile back, got {left:?}"),
            )
        })
        .await
    })
}

fn chromium() -> Spawn {
    Spawn::program(BROWSER_EXECUTABLE)
        .args(["--headless", "--disable-gpu", "--no-first-run"])
        .args([
            "--remote-debugging-address=127.0.0.1",
            "--remote-debugging-port=0",
        ])
        .arg(format!("--user-data-dir={PROFILE}"))
        .arg("about:blank")
        .env("HOME", PROFILE)
        .env("CHROME_DEVEL_SANDBOX", BROWSER_SANDBOX_HELPER)
}

/// The port `browser` announces.
async fn announced(browser: &mut Process) -> Result<u16, Failed> {
    let mut said = String::new();
    while let Some(event) = browser.events.recv().await {
        match event {
            ProcessEvent::Output {
                stream: Stream::Stderr,
                data,
            } => {
                said.push_str(&String::from_utf8_lossy(&data));
                let port = said
                    .split_once(ANNOUNCED)
                    .and_then(|(_before, address)| address.split_once('/'));
                if let Some((port, _path)) = port {
                    return Ok(port.parse()?);
                }
            }
            ProcessEvent::Output { .. } | ProcessEvent::Omitted { .. } => {}
            ProcessEvent::Ended { .. } => break,
        }
    }
    Err(Failed::from(format!(
        "the browser never listened: {said:?}"
    )))
}

/// What the `DevTools` server on the guest's loopback `port` says of itself,
/// up to its address: Chromium keeps the connection open once it has answered.
async fn version(agent: &dyn GuestAgent, port: u16) -> Result<String, Failed> {
    let mut link = agent.dial_loopback(port).await?;
    link.write_all(VERSION).await?;
    let mut answer = Vec::new();
    loop {
        let more = link.read_buf(&mut answer).await? > 0;
        let said = String::from_utf8_lossy(&answer);
        if !more || said.contains(ADDRESS) {
            return Ok(said.into_owned());
        }
    }
}
