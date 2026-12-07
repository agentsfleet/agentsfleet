//! One boot of one microVM, on a fresh build or a resume, and the one release
//! every boot ends with.
//!
//! In order: a jail user, the image's lock, the bound namespace and its tap
//! and host table, the chroot, the monitor's cgroup leaf, then the jailer.
//! Each piece is kept in [`Parts`] as it is made, so a boot that fails
//! releases exactly what it made, and a parked or destroyed sandbox releases
//! the same pieces the same way.

use std::fs;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use crate::engine::parts::Parts;
use af_cgroup::CGROUP_PROCS;
use afr_cgroup::RunCgroup;
use afr_engine::{Allowlist, Generation, Limits, RESOLV_CONF, Result, until_in_force};
use afr_firewall::{
    Destinations, GUEST_ADDRESS, GUEST_PREFIX_LEN, GuestNamespace, HostScope, TAP, TAP_ADDRESS,
};
use afr_guest_client::{Client, GuestAgent as _};
use tokio::process::{Child, Command};

use super::vm::Vm;
use super::{Kept, Reach, Shared};
use crate::admission::Reservation;
use crate::config::FirecrackerTuning;
use crate::console;
use crate::error::{exited, not_ready, unrendered};
use crate::jail::{self, Furnishing};
use crate::lock::ImageLock;
use crate::machine::{self, Boot, GuestNetwork};
use crate::vsock::VsockRoute;
use af_guest_wire::{AGENT_PORT, GuestEntry};
/// The monitor's two output streams, as each console line names them.
const STDOUT: &str = "stdout";
const STDERR: &str = "stderr";
/// What a process writes to `cgroup.procs` to move itself.
const SELF: &[u8] = b"0";
/// What the ready probe lists: the workspace, the guest agent's root.
const READY_PROBE: &str = ".";

/// Boots the sandbox `kept` describes on its kept disk, held to its plan,
/// and returns once its guest agent answers and the plan reads back in force.
/// It holds `reservation`, its share of the host's admission bound, until it is
/// released.
///
/// # Errors
/// Any step failed; what the boot made is released before the error returns,
/// and the sandbox's directory and image stay for the caller.
pub(crate) async fn boot(shared: &Arc<Shared>, kept: Kept, reservation: Reservation) -> Result<Vm> {
    let mut parts = Parts {
        reservation: Some(reservation),
        ..Parts::default()
    };
    let client = match start(shared, &kept, &mut parts).await {
        Ok(client) => client,
        Err(error) => {
            parts.release(&kept).await;
            return Err(error);
        }
    };
    let generation = kept.plan.generation;
    let vm = Vm::new(Arc::clone(shared), kept, client, parts);
    settled(vm, generation, shared.config.tuning.ready_timeout).await
}

/// `vm` once its plan reads back in force as `generation` within `within`;
/// a plan that never does ends the monitor and releases what the boot made,
/// and the sandbox's directory and image stay for the caller.
///
/// # Errors
/// The plan did not read back in force.
pub(super) async fn settled(vm: Vm, generation: Generation, within: Duration) -> Result<Vm> {
    match until_in_force(&vm, generation, within).await {
        Ok(()) => Ok(vm),
        Err(error) => {
            let _logged = Box::new(vm).release().await;
            Err(error)
        }
    }
}

/// Makes every piece of one boot into `parts`, then dials its guest agent.
async fn start(shared: &Shared, kept: &Kept, parts: &mut Parts) -> Result<Client> {
    let config = &shared.config;
    let jail = parts.jail.insert(shared.jails.claim()?);
    let owner = jail.owner();
    let image = kept.layout.image();
    parts.lock = Some(ImageLock::take(&image)?);
    jail::own(&image, owner, jail::FILE_MODE)?;
    let namespace = parts
        .namespace
        .insert(GuestNamespace::create(&kept.layout.namespace())?);
    let network = join(
        namespace,
        &kept.plan.reach,
        owner,
        config.tuning.host_subnet,
        &mut parts.scope,
    )?;
    let granted = kept.granted.limits();
    let entry = guest_entry_with_shm(
        granted,
        config.tuning.sizes,
        config.tuning.shared_memory_share,
    )
    .arguments();
    let browser = super::toolbox_browser::installed(config.toolbox.root());
    let names = names(&kept.plan.reach, browser);
    let boot = Boot {
        granted: &kept.granted,
        entry: &entry,
        io_bytes_per_second: config.tuning.io_bytes_per_second,
        network,
        names: names.is_some(),
    };
    let rendered = machine::render(&boot, TAP).map_err(unrendered)?;
    let toolbox = config.toolbox.device()?;
    let (layout, binaries) = (kept.layout.clone(), config.tuning.binaries.clone());
    // The kernel and initramfs are copied in whole for every boot: a blocking
    // thread's work, never a runtime thread's.
    tokio::task::spawn_blocking(move || {
        let with = Furnishing {
            binaries: &binaries,
            toolbox,
            config: &rendered,
            names: names.as_deref(),
        };
        jail::furnish(&layout, owner, with)
    })
    .await??;
    let cgroup = parts.cgroup.insert(RunCgroup::create(
        &config.cgroup_root,
        kept.id.as_str(),
        &monitor_limits(granted, &config.tuning),
        config.tuning.write_cache_bytes,
    )?);
    let argv = jail::jailer_arguments(
        &kept.layout,
        kept.id.as_str(),
        owner,
        &config.tuning.binaries,
    );
    let held = parts
        .child
        .get_mut()
        .unwrap_or_else(PoisonError::into_inner);
    let child = held.insert(spawn(
        &config.tuning.binaries.jailer,
        argv,
        &cgroup.procs(),
        kept.id.as_str(),
    )?);
    ready(child, &kept.layout, owner, config).await
}

/// Gives the guest a tap and joins its namespace to the host when `reach`
/// reaches a network, keeping the host scope in `scope`; says where the
/// guest sits on it.
fn join(
    namespace: &GuestNamespace,
    reach: &Reach,
    owner: (u32, u32),
    host_subnet: [u8; 2],
    scope: &mut Option<HostScope>,
) -> Result<Option<GuestNetwork>> {
    let destinations = match reach {
        Reach::Isolated => return Ok(None),
        Reach::Public => Destinations::Public,
        Reach::Allowed(allowlist) => Destinations::Listed(allowlist),
    };
    namespace.attach_tap(owner)?;
    *scope = Some(HostScope::guarded_in(
        namespace.fd(),
        destinations,
        afr_firewall::HostSubnet::from_octets(host_subnet),
    )?);
    Ok(Some(GuestNetwork {
        address: GUEST_ADDRESS,
        gateway: TAP_ADDRESS,
        prefix_len: GUEST_PREFIX_LEN,
    }))
}

/// The names drive's text for `reach`: its hosts file, a NUL, and the
/// resolver-less resolver file. A browser-capable public guest starts with
/// a hosts mount the supervisor can replace after admitting a name.
fn names(reach: &Reach, browser: bool) -> Option<String> {
    let hosts = match reach {
        Reach::Public if !browser => return None,
        Reach::Public | Reach::Isolated => Allowlist::default().hosts_file(),
        Reach::Allowed(allowlist) => allowlist.hosts_file(),
    };
    Some(format!("{hosts}\0{RESOLV_CONF}"))
}

/// What the guest entry is told for `granted`: its `/dev/shm` share, its
/// tenant leaf's process cap and the guest agent's `sizes`. The process cap is
/// enforced inside the guest, on the tenant alone.
#[cfg(test)]
pub(super) const fn guest_entry(granted: &Limits, sizes: af_guest_wire::Sizes) -> GuestEntry {
    guest_entry_with_shm(granted, sizes, afr_engine::SHARED_MEMORY_SHARE)
}

pub(super) const fn guest_entry_with_shm(
    granted: &Limits,
    sizes: af_guest_wire::Sizes,
    shared_memory_share: u64,
) -> GuestEntry {
    GuestEntry::new(
        granted.shared_memory_bytes_for(shared_memory_share),
        granted.pids,
        sizes,
    )
}

/// The monitor's cgroup: the guest's memory and `tuning`'s monitor overhead
/// beside it, and the guest's processors. `afr_cgroup` throttles the monitor
/// at this memory and caps it `tuning`'s write cache above, and admission
/// reserves this memory, not the cap. The process count is the tenant's, and
/// `afr_cgroup` writes none on the monitor's cgroup.
pub(super) fn monitor_limits(granted: &Limits, tuning: &FirecrackerTuning) -> Limits {
    Limits {
        memory_bytes: granted
            .memory_bytes
            .saturating_add(tuning.monitor_overhead_bytes),
        ..*granted
    }
}

/// Starts the jailer with `argv` inside the cgroup whose `cgroup.procs` is
/// `procs`, so the monitor it becomes is born there, and relays its two
/// output streams, the guest's console, to the log under `sandbox_id`.
fn spawn(
    jailer: &Path,
    argv: Vec<std::ffi::OsString>,
    procs: &Path,
    sandbox_id: &str,
) -> Result<Child> {
    let join = fs::OpenOptions::new()
        .write(true)
        .open(procs)
        .map_err(afr_cgroup::error::cgroup(CGROUP_PROCS))?;
    let mut command = Command::new(jailer);
    // The monitor needs nothing of the root runner's environment, its
    // credential least of all.
    command
        .args(argv)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let hook = move || join_cgroup(&join);
    // SAFETY: the hook runs in the child between fork and exec, where only
    // async-signal-safe calls are sound. It makes one `write` system call on
    // a file opened before the fork and owned by the hook, and allocates
    // nothing, so the jailer, and the monitor it execs, is born in the leaf.
    unsafe { command.pre_exec(hook) };
    let mut child = command.spawn()?;
    // Both streams were piped above, so each is there to take.
    child.stdout.take().into_iter().for_each(|stdout| {
        tokio::spawn(console::relay(sandbox_id.to_owned(), STDOUT, stdout));
    });
    child.stderr.take().into_iter().for_each(|stderr| {
        tokio::spawn(console::relay(sandbox_id.to_owned(), STDERR, stderr));
    });
    Ok(child)
}

/// Moves the calling process into the cgroup whose `cgroup.procs` is `procs`,
/// by writing the placeholder for itself, which the kernel reads as the writer.
fn join_cgroup(procs: &fs::File) -> io::Result<()> {
    rustix::io::write(procs, SELF)
        .map(drop)
        .map_err(io::Error::from)
}

/// The guest's agent, once it lists its workspace, dialled through the
/// socket its monitor, running as `owner`, made in `layout`'s jail. A monitor
/// that exits first is refused with how it ended, and a guest silent past the
/// ready timeout as not ready.
async fn ready(
    child: &mut Child,
    layout: &jail::Layout,
    (uid, _gid): (u32, u32),
    config: &super::FirecrackerConfig,
) -> Result<Client> {
    let waited = config.tuning.ready_timeout;
    let (jail, socket) = layout.socket();
    let route = VsockRoute::new(jail.to_owned(), socket, uid, AGENT_PORT, waited);
    let answered = async {
        let client =
            Client::dial_with_timeout(route, config.tuning.guest_call_timeout, config.tuning.sizes)
                .await?;
        client.list_dir(READY_PROBE).await?;
        Ok::<_, af_guest_wire::Error>(client)
    };
    let listed = tokio::select! {
        status = child.wait() => return Err(status.map_or_else(Into::into, exited)),
        listed = tokio::time::timeout(waited, answered) => listed,
    };
    match listed {
        Ok(Ok(client)) => Ok(client),
        Ok(Err(lost)) => Err(not_ready(waited)(lost)),
        Err(_elapsed) => Err(not_ready(waited)(
            io::Error::from(io::ErrorKind::TimedOut).into(),
        )),
    }
}

#[cfg(test)]
#[path = "build_tests.rs"]
mod tests;
