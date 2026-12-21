//! The inner environment on a real kernel, built and driven as the guest
//! agent does.
//!
//! Building one asks for a process with a single thread, and changes that
//! process's file identity for good, so this target has no test harness: it is
//! one process, and its `main` runs each check in order, ending in failure at
//! the first assertion that does not hold. The coverage instrument writes its
//! counters when a process ends by `exit`, which a harness's threads, a child
//! that execs and an init that is killed never do; this process, and the
//! children below that end by `exit`, do.
//!
//! Making namespaces and mounts is user 0's. Without it the one thing proved
//! is that the build is refused with a permission error. With it, the host's
//! mounts stay untouched: a renewal empties `/tmp` and `/dev/shm`, so each is
//! a fresh `tmpfs` in a mount namespace this process owns alone.

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
mod shell_checks;

/// Answers the listing a test runner asks of every binary, then runs the one
/// test: `cargo nextest` lists with `--list --format terse` (and again with
/// `--ignored`) and runs by name in a process of its own, so this binary names
/// its single test and runs it on this one thread, whatever else it is asked.
#[cfg(target_os = "linux")]
#[expect(
    clippy::print_stdout,
    reason = "a harness-less target answers a test runner's listing on stdout"
)]
fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    if arguments.iter().any(|argument| argument == "--list") {
        if !arguments.iter().any(|argument| argument == "--ignored") {
            println!("inner_environment: test");
        }
        return;
    }
    linux::run();
}

#[cfg(target_os = "linux")]
mod linux {
    #![expect(
        clippy::unwrap_used,
        clippy::print_stdout,
        reason = "a harness-less target asserts by panicking and reports through its output"
    )]

    use std::collections::BTreeMap;
    use std::fs::{self, Permissions};
    use std::io::{self, Read as _, Write as _};
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};

    use af_guest_wire::GUEST_USER;
    use afg_agent::{Entry, InnerEnvironment as _};
    use afg_entry::confine::{DEV_SHM, Namespaced};
    use rustix::mount::{
        MountFlags, MountPropagationFlags, UnmountFlags, mount, mount_bind, mount_change, unmount,
    };
    use rustix::process::{getegid, geteuid, getgid, getuid};
    use rustix::thread::{UnshareFlags, unshare_unsafe};

    use crate::shell_checks;

    /// Where scratch directories live: not under `/tmp`, which a renewal
    /// empties.
    const SCRATCH_ROOT: &str = "/var/tmp";
    /// What the hosts file holds before any swap.
    pub(crate) const SEED: &str = "127.0.0.1 localhost\n";
    /// What each swap puts there.
    pub(crate) const FIRST: &str = "10.0.0.7 sandbox\n";
    pub(crate) const SECOND: &str = "10.0.0.8 later\n";

    /// The directories and files every check works in.
    pub(crate) struct World {
        pub(crate) root: PathBuf,
        pub(crate) workspace: PathBuf,
        pub(crate) staging: PathBuf,
        pub(crate) hosts: PathBuf,
        seed: PathBuf,
    }

    impl World {
        fn make(root: &Path) -> Self {
            let open = |path: &Path, mode| {
                fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
            };
            let directory = |name: &str| {
                let path = root.join(name);
                fs::create_dir(&path).unwrap();
                open(&path, 0o755);
                path
            };
            open(root, 0o755);
            let (hosts, seed) = (root.join("hosts"), root.join("seed"));
            fs::write(&hosts, "").unwrap();
            fs::write(&seed, SEED).unwrap();
            open(&hosts, 0o644);
            open(&seed, 0o644);
            Self {
                root: root.to_owned(),
                workspace: directory("workspace"),
                staging: directory("staging"),
                hosts,
                seed,
            }
        }
    }

    pub(super) fn run() {
        let privileged = geteuid().is_root();
        let scratch = tempfile::Builder::new()
            .prefix("afg-inner-")
            .tempdir_in(SCRATCH_ROOT)
            .unwrap();
        if !privileged {
            refused_without_privilege(&World::make(scratch.path()));
            return;
        }
        own_mounts().unwrap();
        // A mount of its own under the scratch directory: a hosts file is
        // swapped beneath its mount, which the kernel refuses when the mount
        // sits on the root of the mount namespace.
        mount(
            "tmpfs",
            scratch.path(),
            "tmpfs",
            MountFlags::NOSUID | MountFlags::NODEV,
            None,
        )
        .unwrap();
        let world = World::make(scratch.path());
        // A bind of another file, as the guest binds the names drive's: one
        // whose root is its own mount point cannot be swapped beneath.
        mount_bind(&world.seed, &world.hosts).unwrap();

        // The guest user's environment is built last: building it changes
        // this thread's file identity.
        let broken = Namespaced::build(
            (0, 0),
            &world.root.join("absent"),
            &world.root.join("absent-hosts"),
            &world.staging,
        )
        .unwrap();
        let rooted =
            Namespaced::build((0, 0), &world.workspace, &world.hosts, &world.staging).unwrap();
        let guest =
            Namespaced::build(GUEST_USER, &world.workspace, &world.hosts, &world.staging).unwrap();
        as_root();

        the_guest_agent_is_never_the_out_of_memory_killers_pick();
        a_process_enters_the_environment_as_the_agent_made_it(&world, &rooted);
        shell_checks::a_tenant_process_is_the_guest_user_in_the_working_directory_it_asked_for(
            &world, &guest,
        );
        shell_checks::a_hosts_swap_reaches_every_process_inside_and_leaves_one_mount(
            &world, &guest,
        );
        shell_checks::a_failed_swap_and_a_failed_renewal_leave_the_environment_refusing_spawns(
            &world, &broken,
        );
        shell_checks::a_renewal_ends_every_process_and_empties_every_tree_a_tenant_wrote(
            &world, &guest,
        );
        shell_checks::a_process_with_no_descriptor_to_spare_is_refused_with_the_kernels_reason(
            &world, &rooted,
        );

        as_root();
        unmount(&world.root, UnmountFlags::DETACH).unwrap();
        shell_checks::end_inits();
    }

    /// A build without privilege is refused for lacking it, before it changes
    /// anything of this process.
    fn refused_without_privilege(world: &World) {
        let refused = Namespaced::build(GUEST_USER, &world.workspace, &world.hosts, &world.staging)
            .unwrap_err();

        let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(&refused);
        let mut denied = false;
        while let Some(failure) = cause {
            denied |= failure
                .downcast_ref::<io::Error>()
                .is_some_and(|failure| failure.kind() == io::ErrorKind::PermissionDenied);
            cause = failure.source();
        }
        assert!(
            denied,
            "a build without privilege is refused for it: {refused:?}"
        );
        println!("a build without privilege is refused");
    }

    /// A mount namespace of this process's own, with a fresh `tmpfs` where a
    /// renewal empties, and shared mounts as the guest has them, so a mount
    /// made here reaches an inner environment, downstream of it.
    fn own_mounts() -> io::Result<()> {
        // SAFETY: this process has one thread, so it shares its file-system
        // state with no other.
        unsafe { unshare_unsafe(UnshareFlags::NEWNS) }?;
        mount_change(
            "/",
            MountPropagationFlags::REC | MountPropagationFlags::PRIVATE,
        )?;
        for target in ["/tmp", DEV_SHM] {
            fs::create_dir_all(target)?;
            mount(
                "tmpfs",
                target,
                "tmpfs",
                MountFlags::NOSUID | MountFlags::NODEV,
                None,
            )?;
        }
        mount_change(
            "/",
            MountPropagationFlags::REC | MountPropagationFlags::SHARED,
        )?;
        Ok(())
    }

    /// Takes this thread's file identity back to user 0, which a build as the
    /// guest user and each call that ends having acted for it leave changed.
    pub(crate) fn as_root() {
        // SAFETY: changes only this thread's file-system group; no memory.
        unsafe { libc::setfsgid(0) };
        // SAFETY: changes only this thread's file-system user; no memory.
        unsafe { libc::setfsuid(0) };
    }

    fn the_guest_agent_is_never_the_out_of_memory_killers_pick() {
        assert_eq!(
            fs::read_to_string("/proc/self/oom_score_adj")
                .unwrap()
                .trim(),
            "-1000"
        );
        println!("the guest agent is never the out-of-memory killer's pick");
    }

    /// What `/proc` says of the calling process, one `key=value` per line.
    fn describe() -> String {
        let namespace = |name: &str| fs::read_link(format!("/proc/self/ns/{name}")).unwrap();
        let oom = fs::read_to_string("/proc/self/oom_score_adj").unwrap();
        let no_new_privs = fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("NoNewPrivs:"))
            .map_or_default(str::trim)
            .to_owned();
        // SAFETY: with no buffer, the call only counts the groups.
        let groups = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
        let (real_user, effective_user) = (getuid().as_raw(), geteuid().as_raw());
        let (real_group, effective_group) = (getgid().as_raw(), getegid().as_raw());
        format!(
            "mnt={}\nipc={}\npid={}\ncwd={}\noom={}\nno_new_privs={no_new_privs}\nids={real_user} {effective_user} {real_group} {effective_group}\ngroups={groups}\n",
            namespace("mnt").display(),
            namespace("ipc").display(),
            namespace("pid").display(),
            std::env::current_dir().unwrap().display(),
            oom.trim(),
        )
    }

    /// What a child that enters the environment through `enter` says of
    /// itself, as it ends by `exit` so its counters are written.
    fn told_by_child(mut enter: Entry) -> BTreeMap<String, String> {
        let (mut heard, mut tell) = io::pipe().unwrap();
        // SAFETY: this process has one thread, so the child is a whole copy
        // of it and may run anything.
        let child = unsafe { libc::fork() };
        assert!(child >= 0, "fork: {}", io::Error::last_os_error());
        if child == 0 {
            drop(heard);
            let said =
                enter().map_or_else(|refused| format!("refused={refused}\n"), |()| describe());
            tell.write_all(said.as_bytes()).unwrap();
            // SAFETY: `exit` runs the handlers that write this child's
            // coverage counters; nothing here runs after it.
            unsafe { libc::exit(0) };
        }
        drop(tell);
        let mut said = String::new();
        heard.read_to_string(&mut said).unwrap();
        let mut status = 0;
        // SAFETY: `status` is a live integer the call writes for its duration.
        let reaped = unsafe { libc::waitpid(child, &raw mut status, 0) };
        assert_eq!(reaped, child);
        assert!(
            libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
            "the child ended with {status}: {said}"
        );
        said.lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect()
    }

    /// A process that enters the environment lives in the namespaces the agent
    /// made: another process, mount and IPC namespace than ours, in the
    /// directory it asked for, pickable by the out-of-memory killer again.
    fn a_process_enters_the_environment_as_the_agent_made_it(world: &World, rooted: &Namespaced) {
        let ours = describe();
        let ours: BTreeMap<_, _> = ours
            .lines()
            .filter_map(|line| line.split_once('='))
            .collect();

        let entering = rooted.entry(&world.workspace).unwrap();
        let told = told_by_child(entering);
        rooted.leave().unwrap();

        for namespace in ["mnt", "ipc", "pid"] {
            assert_ne!(
                told.get(namespace).map(String::as_str),
                ours.get(namespace).copied(),
                "{namespace}: {told:?}"
            );
        }
        assert_eq!(
            told.get("cwd"),
            Some(&world.workspace.display().to_string())
        );
        assert_eq!(
            told.get("oom").map(String::as_str),
            Some("0"),
            "the guest agent's standing is not inherited"
        );
        assert_eq!(told.get("ids").map(String::as_str), Some("0 0 0 0"));
        assert_eq!(told.get("groups").map(String::as_str), Some("0"));
        assert_eq!(
            told.get("no_new_privs").map(String::as_str),
            Some("0"),
            "NO_NEW_PRIVS stays unset so Chromium's setuid sandbox helper can elevate"
        );
        println!("a process enters the environment as the agent made it");
    }
}
