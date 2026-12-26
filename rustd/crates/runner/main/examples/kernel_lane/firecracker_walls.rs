//! The Firecracker trial that one guest never reaches another: its tap
//! address, its vsock and its jail user's files, with same-page merging off.

use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::process::CommandExt as _;
use std::process::Command;

use afr_engine::conformance::{ERRNO, NO_ANSWER, connect};
use afr_engine::{Engine as _, Limits, Network, Sandbox};
use afr_engine_firecracker::FirecrackerEngine;
use libtest_mimic::Failed;

use crate::lane::{Lane, WORKSPACE_IMAGE, id_of, spec};
use crate::run::{expect, run, runtime, shell, within};

/// Where the kernel's same-page merging is switched.
const KSM_RUN: &str = "/sys/kernel/mm/ksm/run";

/// The vsock dial a guest makes at port `$2` of the context `$1`.
const VSOCK_DIAL: &str = "python3 -c 'import socket,sys; s=socket.socket(socket.AF_VSOCK, \
     socket.SOCK_STREAM); s.settimeout(2); \
     print(\"open\" if s.connect_ex((int(sys.argv[1]), int(sys.argv[2]))) == 0 else \"refused\")' ";

/// Two guests: from one, the other's tap address and vsock are unreachable,
/// its jail user opens nothing of the other's, and no page is merged.
pub(crate) fn walled_off(lane: &Lane) -> Result<(), Failed> {
    let (first, second) = (id_of("wall-first"), id_of("wall-second"));
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let near = engine
            .prepare(spec(&engine, &first, Limits::default(), Network::Host)?)
            .await?;
        within(near, async |near| {
            let far = engine
                .prepare(spec(&engine, &second, Limits::default(), Network::Host)?)
                .await?;
            within(far, async |far| walls(&engine, &*near, far.id()).await).await
        })
        .await
    })?;
    let merging = fs::read_to_string(KSM_RUN).unwrap_or_default();
    expect(
        matches!(merging.trim(), "" | "0"),
        format!("same-page merging is off, got {merging:?}"),
    )
}

/// Every wall between the guest `near` and the sandbox `far`.
async fn walls(
    engine: &FirecrackerEngine,
    near: &dyn Sandbox,
    far: &af_core::id::Uuid7,
) -> Result<(), Failed> {
    // Each slot's guest leaves its namespace as `10.69.<slot>.2`.
    for slot in 0..2 {
        let port = u16::try_from(af_guest_wire::AGENT_PORT)?;
        let dial = connect(format!("10.69.{slot}.2"), port);
        let said = run(near.agent(), shell(&dial)).await?.output;
        let said = said.trim();
        expect(
            said.starts_with(ERRNO) || said == NO_ANSWER,
            format!("slot {slot} is unreachable, got {said:?}"),
        )?;
    }
    for cid in [1, 2, 3] {
        for port in [af_guest_wire::AGENT_PORT, af_guest_wire::LOOPBACK_PORT] {
            let said = run(near.agent(), shell(&format!("{VSOCK_DIAL}{cid} {port}")))
                .await?
                .output;
            expect(
                said.trim() != "open",
                format!("vsock {cid}:{port} is closed to a guest"),
            )?;
        }
    }
    let state = &engine.config().state_dir;
    let owner = fs::metadata(state.join(near.id().as_str()).join(WORKSPACE_IMAGE))?;
    let theirs = state.join(far.as_str());
    for target in [theirs.join(WORKSPACE_IMAGE), theirs.join("jail")] {
        let opened = Command::new("/bin/ls")
            .arg(&target)
            .uid(owner.uid())
            .gid(owner.gid())
            .output()?;
        expect(
            !opened.status.success(),
            format!("{} is closed to another jail's user", target.display()),
        )?;
    }
    Ok(())
}
