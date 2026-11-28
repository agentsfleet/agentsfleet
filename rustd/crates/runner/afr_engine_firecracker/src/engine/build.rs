//! One boot of one microVM, on a fresh build or a resume, and the one release
//! every boot ends with.
//!
//! In order: a jail user, the image's lock, the block device the volume is
//! served as, the bound namespace and its tap and host table, the chroot,
//! the monitor's cgroup leaf, then the jailer. Each piece is kept in
//! [`Parts`] as it is made, so a boot that fails releases exactly what it
//! made, and a parked or destroyed sandbox releases the same pieces the same
//! way.

use std::fs;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, PoisonError};

use af_cgroup::CGROUP_PROCS;
use afr_cgroup::{Room, RunCgroup};
use afr_engine::{Allowlist, Limits, RESOLV_CONF, Result, until_in_force};
use afr_firewall::{
    Destinations, GUEST_ADDRESS, GUEST_PREFIX_LEN, GuestNamespace, HostScope, TAP, TAP_ADDRESS,
};
use afr_guest_client::{Client, GuestAgent as _};
use afr_volume::{Attach, DiskBackend, Served};
use tokio::process::{Child, Command};

use super::parts::Parts;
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
    let within = shared.config.tuning.ready_timeout;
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
    parts.lock = Some(ImageLock::take(&kept.layout.image())?);
    let workspace = parts.device.insert(drives(shared, kept, owner).await?);
    let workspace = workspace.node();
    let workspace = (workspace.major, workspace.minor);
    let namespace = parts
        .namespace
        .insert(GuestNamespace::create(&kept.layout.namespace())?);
    let network = join(namespace, &kept.plan.reach, owner, &mut parts.scope)?;
    let granted = kept.granted.limits();
    let entry = guest_entry(granted, config.tuning.sizes).arguments();
    let names = names(&kept.plan.reach);
    let boot = Boot {
        granted: &kept.granted,
        entry: &entry,
        io_bytes_per_second: config.tuning.io_bytes_per_second,
        network,
        names: names.is_some(),
    };
    let rendered = machine::render(&boot, TAP).map_err(unrendered)?;
    let with = Furnishing {
        binaries: &config.tuning.binaries,
        toolbox: config.toolbox.device()?,
        workspace,
        config: &rendered,
        names: names.as_deref(),
    };
    jail::furnish(&kept.layout, owner, with)?;
    let cgroup = parts.cgroup.insert(RunCgroup::create(
        &config.cgroup_root,
        kept.id.as_str(),
        &monitor_limits(granted, &config.tuning),
        room(&config.tuning),
    )?);
    let held = parts
        .child
        .get_mut()
        .unwrap_or_else(PoisonError::into_inner);
    let child = held.insert(jailed(kept, config, owner, &cgroup.procs())?);
    ready(child, &kept.layout, owner, config).await
}

/// Readies the two drives this boot gives its monitor. The scratch image the
/// monitor opens as its own file; the workspace it reaches only as the
/// drive the engine's block layer serves the volume as, which is answered.
/// That drive is recorded as serving the sandbox so a sweep finds one a
/// runner left, and a server that ends under it is attached again within
/// the time a boot may take to answer.
async fn drives(shared: &Shared, kept: &Kept, owner: (u32, u32)) -> Result<Box<dyn Served>> {
    jail::own(&kept.layout.scratch(), owner, jail::FILE_MODE)?;
    let disk: Arc<dyn DiskBackend> = Arc::<afr_volume::Volume>::clone(&kept.volume);
    let (layer, sandbox) = (Arc::clone(&shared.layer), kept.id.to_string());
    let recover_within = shared.config.tuning.ready_timeout;
    let attached = tokio::task::spawn_blocking(move || {
        let attach = Attach {
            owner: &sandbox,
            recover_within,
        };
        layer.attach(disk, attach)
    });
    Ok(attached.await??)
}

/// Starts `kept`'s jailer in the cgroup whose `procs` file is given.
fn jailed(
    kept: &Kept,
    config: &super::FirecrackerConfig,
    owner: (u32, u32),
    procs: &Path,
) -> Result<Child> {
    let binaries = &config.tuning.binaries;
    let argv = jail::jailer_arguments(&kept.layout, kept.id.as_str(), owner, binaries);
    spawn(&binaries.jailer, argv, procs, kept.id.as_str())
}

/// Gives the guest a tap and joins its namespace to the host when `reach`
/// reaches a network, keeping the host scope in `scope`; says where the
/// guest sits on it.
fn join(
    namespace: &GuestNamespace,
    reach: &Reach,
    owner: (u32, u32),
    scope: &mut Option<HostScope>,
) -> Result<Option<GuestNetwork>> {
    let destinations = match reach {
        Reach::Isolated => return Ok(None),
        Reach::Public => Destinations::Public,
        Reach::Allowed(allowlist) => Destinations::Listed(allowlist),
    };
    namespace.attach_tap(owner)?;
    *scope = Some(HostScope::guarded(namespace.fd(), destinations)?);
    Ok(Some(GuestNetwork {
        address: GUEST_ADDRESS,
        gateway: TAP_ADDRESS,
        prefix_len: GUEST_PREFIX_LEN,
    }))
}

/// The names drive's text for `reach`: its hosts file, a NUL, and the
/// resolver-less resolver file. A public plan keeps the toolbox's own.
fn names(reach: &Reach) -> Option<String> {
    let hosts = match reach {
        Reach::Public => return None,
        Reach::Isolated => Allowlist::new(Vec::new()).ok()?.hosts_file(),
        Reach::Allowed(allowlist) => allowlist.hosts_file(),
    };
    Some(format!("{hosts}\0{RESOLV_CONF}"))
}

/// What the guest entry is told for `granted`: its `/dev/shm` share, its
/// tenant leaf's process cap and the guest agent's `sizes`. The process cap is
/// enforced inside the guest, on the tenant alone.
pub(super) const fn guest_entry(granted: &Limits, sizes: af_guest_wire::Sizes) -> GuestEntry {
    GuestEntry::new(granted.shared_memory_bytes(), granted.pids, sizes)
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

/// The monitor's cgroup's room: its leaf for the guest gives back the
/// monitor overhead `monitor_limits` added, and its cap sits the write cache
/// above its throttle.
pub(super) const fn room(tuning: &FirecrackerTuning) -> Room {
    Room {
        reserve_bytes: tuning.monitor_overhead_bytes,
        write_cache_bytes: tuning.write_cache_bytes,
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
    let hook = move || {
        rustix::io::write(&join, SELF)
            .map(drop)
            .map_err(io::Error::from)
    };
    // SAFETY: the hook runs in the child between fork and exec, where only
    // async-signal-safe calls are sound. It makes one `write` system call on
    // a file opened before the fork and owned by the hook, and allocates
    // nothing, so the jailer, and the monitor it execs, is born in the leaf.
    unsafe { command.pre_exec(hook) };
    let mut child = command.spawn()?;
    if let Some(stdout) = child.stdout.take() {
        tokio::spawn(console::relay(sandbox_id.to_owned(), STDOUT, stdout));
    }
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(console::relay(sandbox_id.to_owned(), STDERR, stderr));
    }
    Ok(child)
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
        let client = Client::dial(route, config.tuning.sizes).await?;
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
