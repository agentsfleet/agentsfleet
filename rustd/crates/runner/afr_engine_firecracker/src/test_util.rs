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

use af_cgroup::{CGROUP_ROOT, SUBTREE_CONTROL};
use af_core::env::{EnvSource as _, ProcessEnv};
use af_crypto::signature::testing::EcdsaP256Signer;
use afr_engine::{HostPaths, HostProbe, Limits, REQUIRED_CONTROLLERS, Resources, boot};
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
#[derive(Debug)]
pub struct Lease {
    resources: Box<dyn Resources>,
    cgroup: PathBuf,
    state: tempfile::TempDir,
}

impl Lease {
    /// Where the engine keeps each sandbox's directory.
    #[must_use]
    pub fn sandboxes(&self) -> PathBuf {
        self.state.path().join("runs")
    }

    /// Unmounts the toolbox and removes the state and the cgroup. Call it
    /// after the engine has been dropped.
    ///
    /// # Errors
    /// The toolbox stayed mounted.
    pub fn close(self) -> afr_engine::Result<()> {
        let closed = self.resources.close();
        // A cgroup with a process left in it stays; nothing else cleans it.
        drop(fs::remove_dir(&self.cgroup));
        closed
    }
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
    };
    let state = tempfile::Builder::new()
        .prefix(PREFIX)
        .tempdir_in(STATE_PARENT)
        .map_err(|error| format!("{STATE_PARENT}: {error}"))?;
    let cgroup = delegate(state.path()).map_err(|error| format!("cgroup delegation: {error}"))?;
    let signer = EcdsaP256Signer::generate();
    let release = Release::signed_by(&signer.public_key_der(), env!("CARGO_PKG_VERSION"));
    let home = ToolboxHome::open(state.path().join("toolbox"))
        .map_err(|error| format!("toolbox home: {error}"))?;
    stage(&signer, &release, &image, &home)
        .map_err(|error| format!("staging {}: {error}", image.display()))?;
    let paths = HostPaths {
        cgroup_root: cgroup.clone(),
        state_dir: state.path().join("runs"),
    };
    let backend = FirecrackerBackend {
        release: &release,
        home: &home,
        tuning,
    };
    let booted = boot(backend, &paths).map_err(|error| format!("boot: {error}"))?;
    Ok(KvmHost {
        engine: booted.started.engine,
        probe: booted.probe,
        lease: Lease {
            resources: booted.started.resources,
            cgroup,
            state,
        },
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
