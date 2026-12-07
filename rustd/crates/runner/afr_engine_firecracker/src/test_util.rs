//! A Firecracker engine for a suite on a KVM host (M-TEST-UTIL).
//!
//! The kernel lane's boot, for the suites that drive a runner end to end: the
//! toolbox image the build made, staged and signed with a key made here as a
//! host stages a release, then the engine booted over a cgroup delegated to
//! it. Each [`boot`] has a state directory and a cgroup of its own, so two
//! suites never sweep each other's sandboxes. It refuses, naming what is
//! missing, rather than skip.

use std::fs;
use std::path::{Path, PathBuf};

use af_cgroup::{CGROUP_PROCS, CGROUP_ROOT, SUBTREE_CONTROL};
use af_core::env::{EnvSource as _, ProcessEnv};
use af_crypto::signature::testing::EcdsaP256Signer;
use afr_cgroup::RunCgroup;
use afr_engine::{HostPaths, HostProbe, Limits, REQUIRED_CONTROLLERS, Resources, Sweep, boot};
use afr_image::{
    MANIFEST_SUFFIX, Release, SIGNATURE_SUFFIX, TOOLBOX_PREFIX, TOOLBOX_SUFFIX, ToolboxHome,
};
use base64::Engine as _;

use crate::{Binaries, FirecrackerBackend, FirecrackerEngine, FirecrackerTuning};

/// The toolbox image the build made, with its manifest beside it.
pub const TOOLBOX_VARIABLE: &str = "AFR_TOOLBOX_IMAGE";
/// The guest kernel the monitor boots.
pub const GUEST_KERNEL_VARIABLE: &str = "AFR_GUEST_KERNEL";
/// The guest's initial file system.
pub const GUEST_INITRD_VARIABLE: &str = "AFR_GUEST_INITRD";
/// Where a boot's state is made: on a disk, as a host's is, and short, for
/// socket paths.
const STATE_PARENT: &str = "/var/tmp";
/// What a boot's state directory and cgroup are named for.
const PREFIX: &str = "afr-kvm-";
/// The state directory's folder the engine keeps each sandbox's directory in.
const RUNS: &str = "runs";
/// The manifest's extension, beside an image's `.erofs`.
const MANIFEST_EXTENSION: &str = "json";

/// A booted Firecracker engine and everything that keeps it standing.
#[derive(Debug)]
pub struct KvmHost {
    /// Builds each sandbox.
    pub engine: FirecrackerEngine,
    /// What the boot measured of the host, as a heartbeat reports it.
    pub probe: HostProbe,
    /// Closes the host once the engine and its sandboxes are gone.
    pub lease: Lease,
}

/// The state and the toolbox mount behind a [`KvmHost`]'s engine.
///
/// Dropped, as a failing suite drops it mid-run, it releases what [`close`]
/// does: whatever sandbox is left is killed through its cgroup, the toolbox
/// unmounted, and the boot's cgroup and state removed, so no suite leaves a
/// cgroup at the host's root.
///
/// [`close`]: Lease::close
#[derive(Debug)]
pub struct Lease {
    /// Taken by the first release: the boot's own, once it has booted.
    resources: Option<Box<dyn Resources>>,
    cgroup: PathBuf,
    state: tempfile::TempDir,
}

impl Lease {
    /// What still stands of the engine's sandboxes: each sandbox directory in
    /// the state directory, as the engine's sweep names one, and each cgroup
    /// leaf under the boot's cgroup. Empty once every run's sandbox is gone.
    #[must_use]
    pub fn left(&self) -> Vec<PathBuf> {
        let runs = self.runs();
        let entries = fs::read_dir(&runs)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| {
                let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                (entry.file_name().to_string_lossy().into_owned(), is_dir)
            });
        let directories = crate::sweep::selected(Sweep::Leftovers, entries)
            .into_iter()
            .map(|id| runs.join(id.as_str()));
        directories.chain(self.leaves()).collect()
    }

    /// The process identifier of every monitor running in a sandbox's cgroup
    /// leaf: the host's own view of each microVM.
    #[must_use]
    pub fn monitors(&self) -> Vec<u32> {
        let mut found = Vec::new();
        let mut cgroups = self.leaves();
        while let Some(cgroup) = cgroups.pop() {
            if let Ok(procs) = fs::read_to_string(cgroup.join(CGROUP_PROCS)) {
                found.extend(procs.lines().filter_map(|pid| pid.parse::<u32>().ok()));
            }
            cgroups.extend(children(&cgroup));
        }
        found
    }

    /// Unmounts the toolbox and removes the state and the cgroup. Call it
    /// after the engine has been dropped.
    ///
    /// # Errors
    /// The toolbox stayed mounted.
    pub fn close(mut self) -> afr_engine::Result<()> {
        self.release()
    }

    /// Where the engine keeps each sandbox's directory.
    fn runs(&self) -> PathBuf {
        self.state.path().join(RUNS)
    }

    /// The cgroup leaves below the boot's cgroup: one per sandbox.
    fn leaves(&self) -> Vec<PathBuf> {
        children(&self.cgroup)
    }

    /// Kills and removes every sandbox left, then unmounts the toolbox and
    /// removes the boot's cgroup. A second release finds nothing to do.
    fn release(&mut self) -> afr_engine::Result<()> {
        let _swept = crate::sweep::sweep(Sweep::Leftovers, &self.runs(), &self.cgroup);
        for leaf in self.leaves() {
            // A leaf the sweep could not name; one that will not go is left
            // in the boot's cgroup, which then stays with it.
            drop(RunCgroup::leftover(leaf).remove());
        }
        let closed = self.resources.take().map_or(Ok(()), Resources::close);
        // A cgroup with a process left in it stays; nothing else cleans it.
        drop(fs::remove_dir(&self.cgroup));
        closed
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        drop(self.release());
    }
}

/// The cgroups directly below `cgroup`.
fn children(cgroup: &Path) -> Vec<PathBuf> {
    fs::read_dir(cgroup)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// Boots Firecracker as a runner host does, over the image the environment
/// names.
///
/// # Errors
/// Every prerequisite the host lacks, or the boot's own refusal.
pub fn boot_host() -> Result<KvmHost, String> {
    let env = |variable: &str| {
        ProcessEnv
            .get(variable)
            .map(PathBuf::from)
            .ok_or_else(|| format!("{variable} names no file"))
    };
    let image = env(TOOLBOX_VARIABLE)?;
    let tuning = FirecrackerTuning {
        binaries: Binaries {
            kernel: env(GUEST_KERNEL_VARIABLE)?,
            initrd: env(GUEST_INITRD_VARIABLE)?,
            ..Binaries::default()
        },
        first_jail_id: crate::FIRST_JAIL_ID,
        ready_timeout: afr_engine::DEFAULT_READY_TIMEOUT,
        io_bytes_per_second: afr_cgroup::DEFAULT_IO_BYTES_PER_SECOND,
        sizes: af_guest_wire::Sizes::DEFAULT,
        limits: Limits::default(),
        memory_overcommit: crate::MEMORY_OVERCOMMIT,
        disk_overcommit: crate::DISK_OVERCOMMIT,
        monitor_overhead_bytes: crate::MONITOR_OVERHEAD_BYTES,
        write_cache_bytes: crate::WRITE_CACHE_BYTES,
        warm_pool: crate::WARM_POOL,
        ..FirecrackerTuning::default()
    };
    let state = tempfile::Builder::new()
        .prefix(PREFIX)
        .tempdir_in(STATE_PARENT)
        .map_err(|error| format!("{STATE_PARENT}: {error}"))?;
    let cgroup = delegate(state.path()).map_err(|error| format!("cgroup delegation: {error}"))?;
    // Held from here, so a boot refused below still removes the cgroup.
    let mut lease = Lease {
        resources: None,
        cgroup: cgroup.clone(),
        state,
    };
    let state = lease.state.path();
    let signer = EcdsaP256Signer::generate();
    let release = Release::signed_by(&signer.public_key_der(), env!("CARGO_PKG_VERSION"));
    let home = ToolboxHome::open(state.join("toolbox"))
        .map_err(|error| format!("toolbox home: {error}"))?;
    stage(&signer, &release, &image, &home)
        .map_err(|error| format!("staging {}: {error}", image.display()))?;
    let paths = HostPaths {
        cgroup_root: cgroup,
        state_dir: state.join(RUNS),
    };
    let backend = FirecrackerBackend {
        release: &release,
        home: &home,
        tuning,
    };
    let booted = boot(backend, &paths).map_err(|error| format!("boot: {error}"))?;
    lease.resources = Some(booted.started.resources);
    Ok(KvmHost {
        engine: booted.started.engine,
        probe: booted.probe,
        lease,
    })
}

/// Stages `image` in `home` as a deploy does: the image, the manifest the
/// build wrote beside it and that manifest's signature, each named for the
/// manifest's digest.
fn stage(
    signer: &EcdsaP256Signer,
    release: &Release,
    image: &Path,
    home: &ToolboxHome,
) -> Result<(), String> {
    let wrote = |error: std::io::Error| error.to_string();
    let manifest = fs::read(image.with_extension(MANIFEST_EXTENSION)).map_err(wrote)?;
    let signature = base64::engine::general_purpose::STANDARD.encode(signer.sign(&manifest));
    let digest = release
        .verify(&manifest, signature.as_bytes())
        .map_err(|error| error.to_string())?
        .sha256()
        .to_owned();
    let named = home.incoming().join(format!("{TOOLBOX_PREFIX}{digest}"));
    let mut staged = named.clone().into_os_string();
    staged.push(MANIFEST_SUFFIX);
    fs::write(&staged, &manifest).map_err(wrote)?;
    staged.push(SIGNATURE_SUFFIX);
    fs::write(&staged, signature).map_err(wrote)?;
    let mut copied = named.into_os_string();
    copied.push(TOOLBOX_SUFFIX);
    fs::copy(image, copied).map_err(wrote)?;
    Ok(())
}

/// Delegates the run controllers from the cgroup v2 root to a cgroup made
/// for this boot, which the engine makes each sandbox's cgroup under.
fn delegate(state: &Path) -> std::io::Result<PathBuf> {
    let enable = REQUIRED_CONTROLLERS
        .map(|controller| format!("+{controller}"))
        .join(" ");
    fs::write(Path::new(CGROUP_ROOT).join(SUBTREE_CONTROL), &enable)?;
    let name = state.file_name().unwrap_or_default();
    let cgroup = Path::new(CGROUP_ROOT).join(name);
    fs::create_dir(&cgroup)?;
    fs::write(cgroup.join(SUBTREE_CONTROL), &enable)?;
    Ok(cgroup)
}
