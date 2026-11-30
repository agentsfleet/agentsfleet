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
    use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};

    use af_guest_wire::GUEST_USER;
    use afg_agent::{Entry, InnerEnvironment as _};
    use afg_entry::confine::{DEV_SHM, Namespaced};
    use afg_entry::track::Watch;
    use rustix::mount::{
        MountFlags, MountPropagationFlags, UnmountFlags, mount, mount_bind, mount_change, unmount,
    };
    use rustix::process::{
        Pid, Resource, Rlimit, Signal, getegid, geteuid, getgid, getrlimit, getuid, kill_process,
        setrlimit,
    };
    use rustix::thread::{UnshareFlags, unshare_unsafe};

    /// Where scratch directories live: not under `/tmp`, which a renewal
    /// empties.
    const SCRATCH_ROOT: &str = "/var/tmp";
    /// What the hosts file holds before any swap.
    const SEED: &str = "127.0.0.1 localhost\n";
    /// What each swap puts there.
    const FIRST: &str = "10.0.0.7 sandbox\n";
    const SECOND: &str = "10.0.0.8 later\n";

    /// The directories and files every check works in.
    struct World {
        root: PathBuf,
        workspace: PathBuf,
        staging: PathBuf,
        hosts: PathBuf,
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
        a_tenant_process_is_the_guest_user_in_the_working_directory_it_asked_for(&world, &guest);
        a_hosts_swap_reaches_every_process_inside_and_leaves_one_mount(&world, &guest);
        a_failed_swap_and_a_failed_renewal_leave_the_environment_refusing_spawns(&world, &broken);
        a_renewal_ends_every_process_and_empties_every_tree_a_tenant_wrote(&world, &guest);
        a_process_with_no_descriptor_to_spare_is_refused_with_the_kernels_reason(&world, &rooted);

        as_root();
        unmount(&world.root, UnmountFlags::DETACH).unwrap();
        end_inits();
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
    fn as_root() {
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
        // SAFETY: with no buffer, the call only counts the groups.
        let groups = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
        let (real_user, effective_user) = (getuid().as_raw(), geteuid().as_raw());
        let (real_group, effective_group) = (getgid().as_raw(), getegid().as_raw());
        format!(
            "mnt={}\nipc={}\npid={}\ncwd={}\noom={}\nids={real_user} {effective_user} {real_group} {effective_group}\ngroups={groups}\n",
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
        println!("a process enters the environment as the agent made it");
    }

    /// Prepares a shell that enters `env` before it runs `script` over `arg`.
    fn shell(env: &Namespaced, cwd: &Path, script: &str, arg: &Path) -> Command {
        let enter = env.entry(cwd).unwrap();
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", script, "sh"]).arg(arg);
        // SAFETY: the entry makes system calls on what `entry` opened before
        // the fork and allocates nothing, as the guest agent's own spawn runs
        // it.
        unsafe { shell.pre_exec(enter) };
        shell
    }

    /// What `script` prints inside `env`, run to its end.
    fn inside(env: &Namespaced, cwd: &Path, script: &str, arg: &Path) -> String {
        let output = shell(env, cwd, script, arg).output();
        env.leave().unwrap();
        let output = output.unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// A process of `env` that keeps running.
    fn start_inside(env: &Namespaced, cwd: &Path, script: &str) -> Child {
        let child = shell(env, cwd, script, Path::new("/")).spawn();
        env.leave().unwrap();
        child.unwrap()
    }

    /// A tenant process is the guest user with no group beside its own, in
    /// the directory it asked for, and reads the hosts file as it stands.
    fn a_tenant_process_is_the_guest_user_in_the_working_directory_it_asked_for(
        world: &World,
        guest: &Namespaced,
    ) {
        let said = inside(
            guest,
            &world.workspace,
            "id -u; id -g; id -G; cat /proc/self/oom_score_adj; pwd; cat \"$1\"",
            &world.hosts,
        );

        assert_eq!(
            said,
            format!(
                "{}\n{}\n{}\n0\n{}\n{SEED}",
                GUEST_USER.0,
                GUEST_USER.1,
                GUEST_USER.1,
                world.workspace.display()
            )
        );
        println!("a tenant process is the guest user in the directory it asked for");
    }

    /// How many mounts sit on `path`, as this process's mount table lists
    /// them.
    fn mounts_on(path: &Path) -> usize {
        fs::read_to_string("/proc/self/mountinfo")
            .unwrap()
            .lines()
            .filter(|line| {
                line.split(' ')
                    .nth(4)
                    .is_some_and(|at| Path::new(at) == path)
            })
            .count()
    }

    /// A new hosts file is read by processes already inside and by this one,
    /// whole, and exactly one mount stays on the file however often it is
    /// swapped, with nothing left staged.
    fn a_hosts_swap_reaches_every_process_inside_and_leaves_one_mount(
        world: &World,
        guest: &Namespaced,
    ) {
        for swapped in [FIRST, SECOND] {
            guest.hosts(swapped).unwrap();
            as_root();

            let inside = inside(guest, &world.workspace, "cat \"$1\"", &world.hosts);
            assert_eq!(inside, swapped, "a process inside reads the new file");
            assert_eq!(fs::read_to_string(&world.hosts).unwrap(), swapped);
            assert_eq!(
                mounts_on(&world.hosts),
                1,
                "one mount stays on the hosts file"
            );
            assert_eq!(
                fs::read_dir(&world.staging).unwrap().count(),
                0,
                "nothing stays staged"
            );
        }
        println!("a hosts swap reaches every process inside and leaves one mount");
    }

    /// A swap onto a path with no hosts file mount is refused with the old
    /// file in place and nothing staged; a renewal that cannot empty the
    /// workspace leaves no environment to enter, however often it is tried,
    /// and says so, rather than letting a spawn be born into the one it
    /// ended.
    fn a_failed_swap_and_a_failed_renewal_leave_the_environment_refusing_spawns(
        world: &World,
        broken: &Namespaced,
    ) {
        let swap = broken.hosts("10.9.9.9 refused\n").unwrap_err();
        as_root();
        assert_eq!(swap.kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read_dir(&world.staging).unwrap().count(), 0);

        let renewal = broken.renew().unwrap_err();
        as_root();
        assert_eq!(renewal.kind(), io::ErrorKind::NotFound);
        // With the old init already ended, a second try ends nothing and fails
        // the same way.
        let again = broken.renew().unwrap_err();
        as_root();
        assert_eq!(again.kind(), io::ErrorKind::NotFound);
        let spawn = broken.entry(&world.workspace).err().unwrap();
        assert_eq!(
            spawn.to_string(),
            "[UZ-INTERNAL-003] the inner environment cannot be used: the inner environment is being built again"
        );
        println!("a failed swap and a failed renewal leave the environment refusing spawns");
    }

    /// A renewal ends every process of the old environment, empties the
    /// workspace, the scratch space and the shared memory a tenant wrote, and
    /// leaves an environment a process enters again.
    fn a_renewal_ends_every_process_and_empties_every_tree_a_tenant_wrote(
        world: &World,
        guest: &Namespaced,
    ) {
        let trees = [
            world.workspace.clone(),
            PathBuf::from("/tmp"),
            PathBuf::from(DEV_SHM),
        ];
        for tree in &trees {
            fs::create_dir_all(tree.join("dir/deeper")).unwrap();
            fs::write(tree.join("dir/deeper/file"), b"tenant").unwrap();
            fs::write(tree.join("file"), b"tenant").unwrap();
        }
        let mut sleeper = start_inside(guest, &world.workspace, "exec sleep 300");
        // Reaped as it ends, as the guest agent's runtime does: the old init
        // is reaped only after every process in its namespace is.
        let reaper = std::thread::spawn(move || sleeper.wait());

        guest.renew().unwrap();
        as_root();

        assert_eq!(
            reaper.join().unwrap().unwrap().signal(),
            Some(libc::SIGKILL),
            "the old environment's process is ended with it"
        );
        for tree in &trees {
            assert_eq!(fs::read_dir(tree).unwrap().count(), 0, "{}", tree.display());
        }
        let said = inside(guest, &world.workspace, "echo \"$1\"", Path::new("again"));
        assert_eq!(said, "again\n", "the new environment is entered");
        println!("a renewal ends every process and empties every tree a tenant wrote");
    }

    /// How many descriptors a process may open, set to `current` for as long as
    /// the guard lives.
    struct Limited(Rlimit);

    impl Limited {
        fn to(current: u64) -> Self {
            let before = getrlimit(Resource::Nofile);
            setrlimit(
                Resource::Nofile,
                Rlimit {
                    current: Some(current),
                    maximum: before.maximum,
                },
            )
            .unwrap();
            Self(before)
        }
    }

    impl Drop for Limited {
        fn drop(&mut self) {
            setrlimit(Resource::Nofile, self.0).unwrap();
        }
    }

    /// The lowest descriptor number nothing holds.
    fn first_free_descriptor() -> u64 {
        // Far more than this process holds, and bounded so a failed look never loops.
        (0..65_536_u64)
            .find(|descriptor| fs::symlink_metadata(format!("/proc/self/fd/{descriptor}")).is_err())
            .unwrap()
    }

    /// The operating system's error under `failure`, as its number.
    fn errno_of(failure: &afg_entry::Error) -> Option<i32> {
        std::error::Error::source(failure)
            .and_then(|cause| cause.downcast_ref::<io::Error>())
            .and_then(io::Error::raw_os_error)
    }

    /// With no descriptor to spare, a process cannot be readied to enter the
    /// environment, nor a watch started on a workspace: each is refused with
    /// the kernel's own reason, and the process that is readied is not left
    /// readied.
    fn a_process_with_no_descriptor_to_spare_is_refused_with_the_kernels_reason(
        world: &World,
        rooted: &Namespaced,
    ) {
        let entry = {
            let _none = Limited::to(first_free_descriptor());
            rooted.entry(&world.workspace).err().unwrap()
        };
        let watch = {
            // The disk's descriptor and the workspace's, then none for the group.
            let _two = Limited::to(first_free_descriptor() + 2);
            Watch::over(&world.root, &world.workspace, None).unwrap_err()
        };

        assert_eq!(entry.raw_os_error(), Some(libc::EMFILE));
        assert_eq!(errno_of(&watch), Some(libc::EMFILE));
        assert!(
            rooted.entry(&world.workspace).is_ok(),
            "the environment is still entered"
        );
        rooted.leave().unwrap();
        println!("a process with no descriptor to spare is refused with the kernel's reason");
    }

    /// Ends every init this process started: each is the namespace's last
    /// process, and its end takes whatever is left inside with it.
    fn end_inits() {
        let ours = std::process::id().to_string();
        for entry in fs::read_dir("/proc").unwrap().flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<i32>().ok())
                .and_then(Pid::from_raw)
            else {
                continue;
            };
            let Ok(status) = fs::read_to_string(entry.path().join("status")) else {
                continue;
            };
            if status.lines().any(|line| {
                line.strip_prefix("PPid:")
                    .is_some_and(|parent| parent.trim() == ours)
            }) {
                kill_process(pid, Signal::KILL).unwrap();
            }
        }
    }
}
