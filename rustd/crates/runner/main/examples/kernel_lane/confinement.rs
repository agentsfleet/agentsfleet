//! What a tenant process inside a guest is kept from: it holds no socket of
//! the guest agent's, it is not root, it makes no file where only the guest
//! agent writes, and what it writes lands in an image only its jail's user
//! opens.

use std::fs;
use std::os::unix::fs::MetadataExt as _;

use afr_engine::{Engine as _, Limits};
use libtest_mimic::Failed;

use crate::lane::{Lane, WORKSPACE_IMAGE, id_of, isolated};
use crate::run::{expect, in_sandbox, run, runtime, shell};

/// The sandbox the planting trial runs in.
const PLANT: &str = "plant";
/// Tries to leave a set-user-ID file in the guest's `/run`, then says who it
/// runs as and writes one file where it may.
const PLANT_SCRIPT: &str = "(echo x > /run/planted && chmod u+s /run/planted) \
     2>/dev/null && echo planted || echo sealed; id -u; echo y > /workspace/owned";
/// The user identifier of root, which no tenant process runs as.
const ROOT_UID: u32 = 0;
/// What a socket descriptor's link reads as, before its inode.
const SOCKET: &str = "socket:";
/// Lists the descriptors a tenant process holds.
const LIST_DESCRIPTORS: &str = "ls -l /proc/self/fd";

/// A process the guest agent starts holds no socket: the guest agent's vsock link
/// stays the guest agent's.
pub(crate) fn tenant_holds_no_agent_socket(lane: &Lane) -> Result<(), Failed> {
    let listed = in_sandbox(lane, "link-tenant", Limits::default(), LIST_DESCRIPTORS)?.output;
    expect(
        !listed.contains(SOCKET),
        format!("a tenant process holds a socket:\n{listed}"),
    )
}

/// Nothing a tenant does lands as root: the guest's `/run` takes no file from
/// it, the tenant runs as its own user, and the image its workspace file lands
/// in is owned on the host by its jail's user, not root.
pub(crate) fn plants_nothing(lane: &Lane) -> Result<(), Failed> {
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let id = id_of(PLANT);
        let sandbox = engine.prepare(isolated(&engine, &id)?).await?;
        let said = run(sandbox.agent(), shell(PLANT_SCRIPT)).await;
        let image = lane.run_dir(PLANT).join(WORKSPACE_IMAGE);
        let owner = fs::metadata(image).map(|meta| meta.uid());
        sandbox.destroy().await?;
        let said = said?.output;
        expect(
            said.contains("sealed"),
            format!("/run took a write: {said:?}"),
        )?;
        let uid = said.lines().nth(1).and_then(|uid| uid.trim().parse().ok());
        expect(
            uid.is_some_and(|uid: u32| uid != ROOT_UID),
            format!("runs as its own user, got {said:?}"),
        )?;
        expect(
            owner.as_ref().is_ok_and(|uid| *uid != ROOT_UID),
            format!("the workspace image is owned by {owner:?} on the host"),
        )
    })
}
