#![expect(
    clippy::unwrap_used,
    clippy::print_stdout,
    reason = "a harness-less target asserts by panicking and reports through its output"
)]

use std::fs;
use std::io;
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use af_guest_wire::GUEST_USER;
use afg_agent::InnerEnvironment as _;
use afg_entry::confine::{DEV_SHM, Namespaced};
use afg_entry::track::Watch;
use rustix::process::{Pid, Resource, Rlimit, Signal, getrlimit, kill_process, setrlimit};

use crate::linux::{FIRST, SECOND, SEED, World, as_root};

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
pub(crate) fn a_tenant_process_is_the_guest_user_in_the_working_directory_it_asked_for(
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
pub(crate) fn a_hosts_swap_reaches_every_process_inside_and_leaves_one_mount(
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
pub(crate) fn a_failed_swap_and_a_failed_renewal_leave_the_environment_refusing_spawns(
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
pub(crate) fn a_renewal_ends_every_process_and_empties_every_tree_a_tenant_wrote(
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
pub(crate) fn a_process_with_no_descriptor_to_spare_is_refused_with_the_kernels_reason(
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
pub(crate) fn end_inits() {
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
