# M260 evaluation: two lazy-restore designs and the file-save baseline, on one rented machine

**Date:** Nov 28, 2026: 04:14 PM to 07:03 PM, Coordinated Universal Time (UTC), by the instances' clocks

**Host:** Amazon Web Services (AWS), `ap-south-1`, one `c7i.4xlarge` at a time with nested virtualization on. The dev host was never touched.

**Approved by:** Indy, Nov 28, 2026, as relayed by the agent that started this run. The words, as relayed, were "i also approve doing burst in AWS" and "E or C … I want those two evaluated". That agent relayed the later measurements too.

**Scope:** the spike that `docs/v2/pending/M260_001_P1_DOCS_INFRA_SPIKE_MONITOR_SERVES_ITS_DISK.md` describes, widened to a second design and run off the dev host. Every helper lived under `/eval` on the instance and in a scratch directory on the Mac. Both are deleted, and this file is all the run added to the repository.

**Words.**

- A monitor is a virtual machine monitor, the host process that runs one guest. KVM is Linux's hypervisor.
- The D state is uninterruptible sleep, as `ps` shows it. A p99 is the 99th percentile.
- A seccomp filter is the kernel's list of system calls a process may make. A vCPU is one virtual processor of a guest.
- R2 is Cloudflare's object store, where saved workspaces live. ublk is the kernel's userspace block device.

## Verdict

**Keep the file saves M258 ships, and make them faster with compression and wider transfers. C is the runner-up: its save is the best one measured, and it costs a copy-on-write file system on every host. Do not build E now.**

| Judged on | File-save baseline | C | E |
|---|---|---|---|
| Kill test | passes | passes | passes |
| Correctness | passes | passes | passes |
| Cold restore, first read | third: 15 to 40 s | second: 11 to 29 s, taking its better form on each store | **first: 2 to 5 s** |
| Cold restore, build done | third: 17 to 42 s | second: 14 to 37 s, the same way | first on a fast store, 5 s; level with C on a slow one, 18 to 35 s |
| Save pause for a small change | third: 0.31 s warm, 8.2 s cold | **first: 19 ms** | second: 38 ms, growing with the upload |
| Bytes sent for a 1 MiB change | 1.0 MiB | 1.1 MiB | third: 56 MiB, or 144 MiB when scattered |
| Guest disk speed, random 4 KiB writes each second | **first: 61,474** | third: 6,958 | second: 39,926 |
| After 100 saves | no change expected, not run | third: cold sequential read at a twenty-second | no change |
| A full volume | neighbours unharmed | third: every guest's writes fail | neighbours unharmed; its own reads fail |
| Simplicity | **first: nothing to add** | second: stock Firecracker, shell-sized runner work, a new host file system | third: a patched monitor, a backend, a kernel build, a jail and a network path |
| Control | second: pause and limiter | **first: snapshot, pause, limiter and quota, all measured** | second: discard works; no pause, no limiter of its own |
| Security | **first: nothing new** | second: same jail and filter; a root stream parser unless the diff form is used | third: no seccomp filter, and the store client in the guest-facing process |

**Why the baseline first.** It passes the same tests, it is already built, and it adds no privilege and no host demand. Its numbers here come from a stand-in and are a floor, as "Setup per design" says.

Its restore finished within 1.1 to 1.6 times of the best bulk restore on every store. Its save pause is a third of a second at a turn boundary.

**Why C second.** C wins the save: a 19 ms pause, the exact bytes that changed, and no help from the guest. Its restore is no faster than the baseline's in kind, because both copy the whole workspace first.

C also brings three hazards the baseline does not have. On btrfs a full volume fails every guest and space returns late. On btrfs and on XFS alike, small writes fragment the image.

**Why E third.** E alone reads the log in 2 to 5 seconds on a cold host, and that is its whole lead. On a slow store its build finished no sooner than a bulk restore.

To earn that lead safely, E needs a fetch pool, copy-on-write saves and its lists on disk. It also needs a seccomp filter, a tap device, a second guest kernel and a carried monitor. That is the most code of the three for one number.

**What we should build to make it run better**, in the order the measurements pay.

1. **Compress chunks before they are sealed.** This workspace shrank to between a fifth and a sixth. At 50 MB/s the plain chunks took 140 seconds to fetch and the compressed forms 25 to 28.
2. **Fetch more at once.** Eight connections moved 7.0 GB in 4 to 5 seconds here. The shipped window is four (`af_chunk_store/src/store.rs:30`).
3. **Build C's save only if the walk becomes the problem.** A reflink copy and an extent diff replace the guest's walk. The pair takes 19 ms against 0.31 to 8.2 seconds, with no help from the guest. The diff feeds the chunk store we have, and it needs no `btrfs send`.
4. **Count its cost first.** Every save leaves the image sharing blocks with its parent copy, so later writes fragment it. XFS did no better than btrfs: a cold sequential read fell to a thirtieth, and the reflink copy itself slowed to 255 ms.
5. **Give deleted space back offline.** Firecracker offers the guest no discard. `e2fsck -E discard` on a stopped image returned 2.3 GB after the guest deleted 2 GiB of files.
6. **Reserve disk in admission.** About 40 sparse 16 GiB workspaces fit 100 GiB at 2 GiB each, and 6 fit with reservation. Past the volume's end a guest sees I/O errors, and on btrfs so do its neighbours.
7. **Keep the limiter.** Firecracker's own held a 50 MiB/s cap at 45 MiB/s.

If first-read time on a cold host becomes the product's problem, E is the only design here that answers it. The list under "Why E third" is then the work.

## The two designs and the baseline

**Design E** is a monitor that serves its own disk. BoxLite's monitor answers each guest disk request through a Rust trait, `DiskBackend`, inside the monitor process. The spike put a chunk-lazy disk behind that trait.

**Design C** is copy-on-write on the host file system. The workspace is a raw ext4 image in a btrfs subvolume, and Firecracker reads the file directly. A save is a read-only snapshot plus an upload of what changed.

**The baseline** is what M258 ships: workspaces saved as files. This run stood in for it with a tar stream, since `agentsfleet-guest` was not built here.

Neither design puts a userspace block server on the kernel's input and output (I/O) path. That path is where ublk failed on Nov 28, 2026.

## Machine and versions

| Piece | Version | Source |
|---|---|---|
| Instance | `c7i.4xlarge`, 16 virtual processors, Xeon Platinum 8488C, 32 GiB, nested virtualization enabled at launch | `aws ec2 run-instances --cpu-options NestedVirtualization=enabled`; `lscpu`; `/proc/meminfo` |
| Host | Debian 13.8, image `debian-13-amd64-20261123-2671`, kernel `6.12.118+deb13-cloud-amd64`, `/dev/kvm` present | `/etc/os-release`; `uname -r`; `ls -l /dev/kvm` |
| Disks | 80 GiB gp3 root on ext4; 100 GiB gp3 split into two 50 GiB btrfs file systems; each volume 6000 operations and 600 MiB each second | `lsblk`; the launch's block device mappings |
| Monitor and jailer, C and baseline | Firecracker v1.18.0 and Jailer v1.18.0, SHA-256 `b33f46cd…` and `ddadbaa1…`, the pair the block-layer record ran | `scripts/toolbox/guest.sh pinned`; `pinned.json` |
| Monitor, E | BoxLite `39c3b0081`, version 0.15.0, crates `boxlite-vmm` and `boxlite-hypervisor`, plus the spike patch | `git log -1`; `Cargo.toml:41-45` |
| Monitor crates, E | `imago` 0.2.6, `mio` 1.2.0, `vm-memory` 0.18.0, `virtio-queue` 0.18.0, `linux-loader` 0.14.0, `vm-superio` 0.8.2, `kvm-ioctls` 0.25.0 | the spike's `Cargo.lock`, seeded from BoxLite's |
| Guest kernel, pinned | 6.18.65 from `guest.txt` and `guest.config`, gcc 14.2.0 | `guest.sh pinned`; `pinned.json` |
| Guest kernel, eval | the pinned build plus `CONFIG_X86_MPPARSE=y` and `CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES=y` | the same script over a copy of `guest.config` with two lines added |
| Guest root | Debian 13 `minbase`, 1500 MiB ext4 image, read-only; fio 3.39, gcc 14.2.0, git 2.47.3, e2fsprogs 1.47.2, busybox 1.37.0 | `mmdebstrap` 1.5.7; `dpkg-query` in the tree |
| Host tools | btrfs-progs 6.14, xfsprogs 6.13.0, e2fsprogs 1.47.2, zstd 1.5.7, curl 8.14.1, Python 3.13.5, rustc 1.100.1 | each tool's `--version` |

Every guest ran the eval kernel, on both monitors, so the designs share one guest. The pinned kernel does not boot on BoxLite's monitor, as "Design E" below shows.

## What every run shared

Each guest had 4 virtual processors and 4096 MiB. The kernel command line was `console=ttyS0 reboot=k panic=1 root=/dev/vda ro init=/sbin/eval-init eval.mode=<mode>`.

| Drive | Holds |
|---|---|
| `vda` | the guest root, read-only |
| `vdb` | the workspace, 8 GiB |
| `vdc` | a 1 MiB signal disk; the host writes a word to its first sector and the guest polls it with direct reads |

The guest's first process was a bash script, `eval-init`. Building `agentsfleet-guest` needs the whole `rustd` workspace, so it was not cheap. The script runs one mode and prints `EVAL <uptime> <marker>` on the serial console.

A Python harness stamped each console line with the host's monotonic clock. Every time below is host time, counted from the start of a restore or from the monitor's launch.

The runner stand-in was a bash script that started the monitor as its child and waited for it.

**The workspace.** It is an 8 GiB ext4 image built on the host at `/workspace`. So the guest finds every path where the build left it.

| Part | Size | What |
|---|---|---|
| `.rustup` | 2.7 GiB | Rust 1.100.1 and nightly, default profile |
| `deps` | 1.9 GiB | the Linux 6.18.65 source tree and its build output |
| `repo` | 907 MiB | the BoxLite checkout with its git history, the spike crate, and debug and release build output |
| `.cargo` | 71 MiB | the registry |
| Total | 5,820,520,900 bytes in 243,283 files, 254,977 entries; 6233 MiB used on the image | `du -s --apparent-size -B1`; `find | wc -l`; `df -B1M` |

The check's log is `/workspace/repo/ci/check.log`, 126,694 bytes. "Log readable" means the guest printed its last line. The scripted fix rewrites one string in `boxlite/src/vmm/src/virtio/blk/lazy.rs`, and `cargo build --offline` then compiles two crates.

**The object store.** It was a directory on tmpfs behind a threaded Python HTTP server on loopback, not MinIO. Port 9000 answered at once, and this record calls it the fast store.

Port 9001 waited 30 ms before the first byte and sent 100 MiB each second on each connection. This record calls it the slow store. Those two numbers are an assumption that stands in for R2, and nothing here measured R2.

**The new host.** For C it was the second btrfs file system, and for E a fresh directory on the root volume. Each restore began with `echo 3 > /proc/sys/vm/drop_caches`.

## Setup per design

### Design E

```
python3 patch/apply.py spike/boxlite     # 2 files changed, 21 insertions, 8 deletions; one new file, lazy.rs, 296 lines
cargo build --release                    # spike-monitor, 334 lines, with boxlite-vmm as a path dependency
spike-monitor chunk --image workspace.img --store http://127.0.0.1:9000/e/ws0 --gen 0 --threads 8
spike-monitor run --kernel vmlinux --rootfs rootfs.img --disk-lazy cache.img \
  --store http://127.0.0.1:9000/e/ws0 --gen 3 --signal signal.img --control ctl.sock \
  --cpus 4 --mem 4096 --cmdline "console=ttyS0 reboot=k panic=1 root=/dev/vda ro init=/sbin/eval-init eval.mode=restore"
```

The lazy disk keeps a sparse cache file and three lists with one entry for each 8 MiB chunk. The lists hold the chunk's object, whether it is present and whether it is dirty. A read or write of an absent chunk first fetches the object, inline on the monitor's device thread.

`save N` on the control socket uploads each dirty chunk and a manifest. It holds the disk's lock for the whole upload, so the guest's disk waits.

### Design C

```
mkfs.btrfs -L evalA /dev/nvme1n1p1 && mount -o noatime /dev/nvme1n1p1 /mnt/btrfs
btrfs subvolume create /mnt/btrfs/base/ws0 && cp --sparse=always workspace.img /mnt/btrfs/base/ws0/
btrfs subvolume snapshot -r /mnt/btrfs/base/ws0 /mnt/btrfs/snaps/ws0@0
# each guest: a writable snapshot inside the jail, then the stock jailer
btrfs subvolume snapshot /mnt/btrfs/snaps/ws0@0 <chroot>/ws
jailer --id <name> --exec-file firecracker --uid 60001 --gid 60001 --chroot-base-dir /mnt/btrfs/jail -- --config-file /config.json
# save N: pause, snapshot, resume, then the upload with the guest running
curl --unix-socket <chroot>/run/firecracker.socket -X PATCH http://localhost/vm -d '{"state":"Paused"}'
btrfs subvolume snapshot -r <chroot>/ws /mnt/btrfs/snaps/pr@N
curl --unix-socket <chroot>/run/firecracker.socket -X PATCH http://localhost/vm -d '{"state":"Resumed"}'
btrfs send -q [-p /mnt/btrfs/snaps/pr@N-1] /mnt/btrfs/snaps/pr@N | zstd -3 -T0 | curl -T - http://127.0.0.1:9000/c/pr/N.send.zst
# restore on the second file system, N = 1, 2, 3 in order
curl http://127.0.0.1:9000/c/pr/N.send.zst | zstd -dc | btrfs receive -q /mnt/btrfs-b/recv/<run>
btrfs subvolume snapshot /mnt/btrfs-b/recv/<run>/pr@3 <chroot>/ws
```

The workspace drive had `cache_type` `Writeback`, as `afr_engine_firecracker/src/machine.rs` sets it. The API socket stayed on, since the pause needs it; M258's engine runs `--no-api`. The harness spoke to the socket itself, and `curl` above shows the calls.

No guest had a network, a rate limiter or a control group (cgroup) limit, on either monitor.

### Baseline

The baseline ran stock Firecracker under the jailer on the ext4 root volume. The workspace's files were one `tar | zstd -3` object in the store.

A restore downloaded the object, then booted a guest on an empty ext4 workspace. The guest ran `zstd -dc | tar -x` into it, then read the log and built the fix.

A save was `find /workspace -newer <marker> -type f` and a `tar` of the files it listed into a tmpfs spool, inside the guest. That is one identity read for each entry and a copy of the changed bytes, as `docs/architecture/checkpoints.md` describes the shipped save.

## Results

Each row has its own section below, with the command that made it. Where a design has two forms, the better one on that row is shown and named.

| Measure | E | C | Baseline stand-in |
|---|---|---|---|
| Kill test: runs that left a task in D | 0 of 60 | 0 of 60 | 0 of 40 |
| Kill test: reboots | 0 | 0 | 0 |
| Correctness: restored saves that failed `e2fsck` or a file's hash | 0 of 2 | 0 of 2 | 0 of 2 |
| Save of a 1 MiB change: guest held | 38 ms | 19 ms | 0.31 s |
| Save of a 1 MiB change: bytes sent | 58,720,256 | 1,120,802 | 1,054,720 |
| Full save: bytes sent, compressed | 1,206,768,089 | 1,210,707,934 | 1,213,734,725 |
| Restore to log readable: fast store, slow store, 50 MB/s | 2.06, 4.13, 5.30 s (lazy) | 11.22, 15.41 s (chunks); 29.15 s (streams) | 14.75, 25.95, 39.70 s |
| Restore to build done: fast store, slow store, 50 MB/s | 5.02 s (lazy); 17.85 s (bulk); 34.77 s (lazy) | 13.76, 17.91 s (chunks); 36.82 s (streams) | 16.88, 28.42, 41.72 s |
| Warm start to the init's first line, median | 1.49 s | 1.46 s | 1.30 s |
| Cold 4 KiB read of a block never served, median and p99 | 5.8 and 6.3 ms; 110.6 and 110.6 ms on the slow store | 1.4 and 1.9 ms | 1.0 and 1.6 ms |
| Sequential read and write, 1 MiB at depth 8 | 3,630 and 2,937 MiB/s | 4,311 and 3,649 MiB/s | 3,010 and 3,206 MiB/s |
| Random 4 KiB read and write, depth 16 | 38,923 and 39,926 each second | 71,216 and 6,958 each second | 76,453 and 61,474 each second |
| 4 KiB writes, each with a sync | 236 each second | 112 each second | 102 each second |
| Host processor seconds for each GiB written | 0.25 | 0.21 | 0.23 |
| Host processor seconds for each GiB restored | 0.57 lazy; 2.42 bulk | 2.31 chunks; 3.28 streams | not measured |
| Monitor's resident memory, 2 GiB guest, idle and full | 123 and 1,828 MiB | 119 and 1,824 MiB | as C |
| A 16 GiB workspace on the host: empty, with 5 GiB, after 2 GiB deleted and trimmed | 25 MB, 6.81 GB, 4.48 GB | 6.5 MB, 6.76 GB, 6.76 GB; 4.35 GB offline | 141 MB, 6.76 GB, 6.76 GB; 4.35 GB offline |
| After 100 small saves: cold sequential read, before and after | 233 and 231 MiB/s | 877 and 39 MiB/s | not run |
| A full volume: the neighbour's write errors | 0 | 23 and 8 | 0 |
| The monitor's user and seccomp filter | root as run, 60001 under the jailer; no filter | 60001; filter on | 60001; filter on |

## Entry test: `kill -9`

The bar is that `kill -9` of any process at any moment leaves no task in uninterruptible sleep, the D state, and needs no reboot.

**E, C and the baseline all pass.** In 160 runs no task stayed in D once its process was killed. Every cleanup finished, and neither instance was rebooted.

The kernel's hung-task detector was set to 10 seconds with `sysctl kernel.hung_task_timeout_secs=10`. It logged nothing in any run, and `dmesg` gained no warning, error or call trace.

**Method.** Each case ran ten times. The harness waited for the guest's marker, slept 1 to 3 seconds at random, then sent `SIGKILL` to one process.

It read every task's state with `ps -eLo pid,tid,stat,comm` at 0.05, 0.25, 0.5, 1, 2, 3 and 5 seconds after the kill. It then killed what was left, removed the guest's files and read the states again.

The write workload was `fio` with random 128 KiB direct writes at depth 8 on the workspace. The cold read was `dd` of all of `vdb` with direct reads, after the host dropped its page cache. For E the cold read fetched each chunk from the slow store.

| Design | Guest workload | Process killed | Runs | Monitor afterwards | Tasks seen in D at any sample, with the runs that saw them | In D after cleanup | Longest cleanup | Reboot |
|---|---|---|---|---|---|---|---|---|
| E | writes | monitor | 10 | gone | `spike-monitor` 2, `console` 1, `vcpu0` 1, `vcpu2` 1, `kvm-nx-lpage-re` 1 | none | 0.078 s | no |
| E | writes | runner stand-in | 10 | running, guest I/O went on | `virtio-worker` 1 | none | 0.010 s | no |
| E | writes | object store | 10 | running, guest I/O went on | `virtio-worker` 2 | none | 0.078 s | no |
| E | cold read | monitor | 10 | gone | `vcpu3` 2, `python3` 2, `vcpu1` 1, `virtio-worker` 1, `kworker/u64:2+flush-259:1` 1 | none | 0.030 s | no |
| E | cold read | runner stand-in | 10 | running, guest I/O went on | none | none | 0.082 s | no |
| E | cold read | object store | 10 | the guest read an I/O error in all 10, then shut down | `vcpu0` 3, `vcpu3` 3, `spike-monitor` 2 | none | 0.027 s | no |
| C | writes | monitor | 10 | gone | `firecracker` 1, `fc_api` 1, `fc_vcpu 0` 1, `fc_vcpu 1` 1, `kvm-nx-lpage-re` 1 | none | 0.058 s | no |
| C | writes | runner stand-in | 10 | running, guest I/O went on | none | none | 0.059 s | no |
| C | writes | `btrfs send` of a save in flight | 10 | running, guest I/O went on | `firecracker` 3 | none | 0.062 s | no |
| C | cold read | monitor | 10 | gone | none | none | 0.235 s | no |
| C | cold read | runner stand-in | 10 | running, guest I/O went on | `firecracker` 10, `kworker/u64:2+flush-btrfs-1` 1 | none | 0.516 s | no |
| C | restore, no guest | `btrfs receive` | 10 | none ran | `kworker/u64:*+flush-btrfs-2` 3 | none | 0.208 s | no |
| Baseline | writes | monitor | 10 | gone | `fc_vcpu 0` 1, `fc_vcpu 1` 1, `kworker/…flush-259:1` 1 | none | under 0.01 s | no |
| Baseline | writes | runner stand-in | 10 | running, guest I/O went on | `kworker/…flush-259:1` 3, `firecracker` 1 | none | 0.051 s | no |
| Baseline | cold read | monitor | 10 | gone | `firecracker` 1, `fc_vcpu 2` 1 | none | under 0.01 s | no |
| Baseline | cold read | runner stand-in | 10 | running, guest I/O went on | `firecracker` 10, `jbd2/nvme0n1p1-8` 1 | none | 0.071 s | no |

Source: `python3 helpers/h.py killtest <design> <workload> <victim> 10`, `killrecv 10` and `h3.py killtest_b <workload> <victim>`; 160 rows of `killtest.jsonl`. The baseline rows are stock Firecracker with its image on ext4, and they kept one image across runs.

**Every D state seen, and why none is a stuck task.** No sample held more than two tasks in D, and most held none.

- **Threads of a dying monitor.** `spike-monitor`, `console`, `vcpu*`, `fc_vcpu *`, `fc_api` and `firecracker` appeared once each at 0.05 seconds in a few runs. They were gone at 0.25 seconds, and so was the process.
- **`kvm-nx-lpage-re`.** It is a KVM kernel thread that ran as the killed guest's memory was freed. It showed in one sample of two runs.
- **Writeback threads.** `kworker/…flush-259:1` and `flush-btrfs-*` are the kernel writing dirty pages. Each showed in one sample.
- **`virtio-worker` and `python3`.** The first is BoxLite's device thread waiting on a disk write in a live monitor. The second is the object store. Each showed in one sample.
- **`firecracker`, all ten cold-read runs with the runner killed, on C and on the baseline.** The monitor outlived its runner. It went on reading a cold disk, so its thread sat in D at up to seven of seven samples. A task waiting on a disk read is in D by definition.

That last case is a live reader, and three facts show it. The monitor's I/O counters in `/proc/<pid>/io` advanced after the kill in all twenty runs. Its own `SIGKILL` at cleanup took effect, with no D task afterwards.

Where the monitor itself was killed during a cold read, `firecracker` was in D just before the kill in nine of ten runs on each. On C it was gone at the first sample, 0.05 seconds later. On the baseline it showed once at that sample and never after.

**What a kill left behind.**

| Killed | Left on the host | Removed by |
|---|---|---|
| E's monitor | the cache file, with what the guest had flushed; which chunks were present or dirty was only in the monitor's memory | `rm -r` of the guest's directory |
| C's monitor | the jail directory and the workspace subvolume | `btrfs subvolume delete`, then `rm -r` |
| The runner stand-in | a running monitor with no parent, on either design | `kill -9` of the monitor |
| `btrfs send` | the read-only snapshot, whole | `btrfs subvolume delete` |
| `btrfs receive` | a partial subvolume, in all 10 runs | `btrfs subvolume delete`, 0.208 seconds at most |
| The object store, E | a guest that read I/O errors on its next absent chunk | a new guest |

With the store killed during writes, E's guest saw no error in ten runs. Its writes touched chunks that were already local.

The parent-death signal was tried once each way on E. Without it the monitor was alive one second after its runner's `SIGKILL`. With `prctl(PR_SET_PDEATHSIG, SIGKILL)` it was gone.

After `SIGKILL` of C's monitor during writes, `e2fsck -fy` on a copy of the image replayed the journal. It then corrected one thing, the free blocks count in the superblock, and found nothing else.

## Correctness

**All three pass.** Each restored save passed `e2fsck -fn` with exit 0 and no repair. Every listed file's SHA-256 matched the guest's own list.

**Method** (`python3 helpers/h3.py correctness <design>`). The guest ran a writer that never stopped: it rewrote 1 to 4 MiB files in a `churn` directory, each with a sync. At each of two save points the guest wrote 64 MiB of new files and synced.

The guest then hashed every file outside `churn` with `sha256sum`, wrote that list to a fourth drive, and froze the workspace with `fsfreeze -f`. The host took the save and the guest thawed. The writer was blocked in the kernel for the save, not stopped.

After the second save the writer ran on for 2.5 seconds, and the harness then sent the monitor `SIGKILL`. Each save was restored on the second host from the store alone, checked, and compared with `sha256sum -c`.

| | E | C | Baseline stand-in |
|---|---|---|---|
| Save 1: `e2fsck -fn` on the restored image | exit 0 | exit 0 | exit 0 |
| Save 1: files listed, wrong or missing | 243,292, 0 | 243,292, 0 | 243,292, 0 |
| Save 2, restored after the kill: `e2fsck -fn` | exit 0 | exit 0 | exit 0 |
| Save 2: files listed, wrong or missing | 243,300, 0 | 243,300, 0 | 243,300, 0 |
| Guest held for save 1 and save 2 | 331 and 186 ms | 5.4 and 2.0 s as run, upload included; only the snapshot needs the freeze | 41.7 and 37.7 s |
| Sent for save 1 and save 2 | 553,648,128 and 310,378,496 bytes | 234,537,702 and 196,450,965 bytes | 1,385,257,362 and 1,452,379,358 bytes |
| The killed guest's own disk, `e2fsck -fy` | not checked: a killed monitor's cache cannot be reused | journal replayed; one fix, the free blocks count | journal replayed; exit 0 |

Source: `correctness.jsonl`. E restored with a bulk fetch into a fresh directory, and C with `btrfs receive` of four and five streams. The baseline restored with `tar -x` into a fresh ext4 image.

**What the pass rests on.** The freeze makes the image clean on disk, so each design saved a file system that needs no journal replay. A save taken without it is only crash-consistent, as the killed disks show.

The baseline stand-in sent the whole tree at each save point, which the shipped save does not do. Its 42 seconds are the cost of a full file save, not of an incremental one.

## Saves of the 5 GiB workspace

One guest ran three saves on each design. The first was a full save. The second followed a 1 MiB file written and synced, and the third followed the build of the scripted fix.

| Save | E: guest disk held | E: sent, 8 MiB chunks | E: after `zstd -3` | C: guest paused | C: sent, `btrfs send` stream | C: after `zstd -3` |
|---|---|---|---|---|---|---|
| Full | 4,003 ms | 6,845,104,128 bytes in 816 chunks | 1,206,768,089 | 10.6 ms | 6,627,107,838 bytes | 1,210,707,934 |
| After a 1 MiB change | 38 ms | 58,720,256 bytes in 7 chunks | 4,279,653 | 19.1 ms | 1,120,802 bytes | 1,053,531 |
| After the fix was built | 224 ms | 369,098,752 bytes in 44 chunks | 73,928,756 | 18.3 ms | 165,144,724 bytes | 47,290,564 |

Source: `python3 helpers/h.py saves e ws0` and `saves c pr`; `saves.jsonl`. E's compressed sizes are each chunk compressed alone and summed.

**E's pause is the upload.** The spike holds the disk's lock while it sends. The fast store took about 1.6 GiB each second. At 100 MiB each second the same three saves would hold the guest's disk for about 65, 0.6 and 3.5 seconds.

**C's pause is a snapshot.** Of the 19.1 ms, the snapshot took 16.9 ms and the two Firecracker calls took 2.2 ms. The stream left with the guest running; the full one took 9.6 seconds to send and compress.

**A snapshot under load costs more.** With the guest writing at full speed, ten snapshots took a median of 387 ms with the monitor paused. They ranged from 14 to 486 ms. Without the pause they took 346 ms, from 138 to 362 ms.

Source: `h.py snapload 10`. A snapshot first writes the subvolume's dirty pages, so its time follows what the guest had not yet flushed.

**The reflink alone, guest stopped.** Ten runs each on the 8 GiB image: `cp --reflink=always` took a median of 5.27 ms, from 5.04 to 5.94 ms. `btrfs subvolume snapshot -r` took 5.83 ms, from 4.72 to 6.37 ms, and starting a process cost 1.1 ms of each.

**The `btrfs send -p` stream for the 1 MiB change is 1,120,802 bytes.**

An extent diff of the same two snapshots, from the kernel's file extent map (FIEMAP), found 1,118,208 changed bytes in 10 ranges. Cut into our 8 MiB chunks, those ranges touch 7 chunks, 56 MiB, which is what E sent.

After the build, the extent diff found 164,990,976 bytes in 158 ranges. Those touch 43 chunks, 344 MiB.

**The baseline's save of the 1 MiB change.** Inside the guest, `find -newer` over 254,978 entries took 0.31 seconds in each of three runs. The copy of the one changed file took 3 to 9 ms and held 1,054,720 bytes.

A first walk on a cold cache took 8.2 seconds (`h.py walk c`). A full file save has to read everything. `tar | zstd -3` of the whole workspace took 42 seconds inside the guest, with the file system frozen, and made 1,385,257,362 bytes.

| For a 1 MiB change | E | C | Baseline |
|---|---|---|---|
| Guest held | 38 ms, growing with the upload | 19 ms idle, 0.35 to 0.5 s under writes | 0.31 s walk, plus the copy |
| Bytes sent, uncompressed | 58,720,256 | 1,120,802 | 1,054,720 |
| Needs the guest's help | no | no | yes, the walk runs in the guest |

## Restore on a second host

Each run began with a cold page cache and an empty target. The guest read the last line of the check's log, then applied the scripted fix and built it. Times are seconds from the start of the restore, as median, then lowest to highest.

| Restore | Fast store: log readable | Fast store: build done | Slow store: log readable | Slow store: build done | 50 MB/s in all: log readable | 50 MB/s in all: build done |
|---|---|---|---|---|---|---|
| E, lazy | **2.06** (1.99-2.09) | **5.02** (4.94-5.09) | **4.13** (4.09-4.21) | 24.09 (23.99-24.63) | **5.30** (5.23-5.36) | **34.77** (34.65-34.89) |
| E, bulk prefetch | 12.28 (12.19-12.37) | 14.23 (14.08-14.39) | 15.89 (15.81-16.08) | **17.85** (17.73-18.07) | 143.28 | 145.34 |
| C, chunks fetched into place | 11.22 (11.20-11.23) | 13.76 (13.47-13.78) | 15.41 (15.23-15.55) | 17.91 (17.62-18.06) | 142.31 | 144.53 |
| C, `btrfs receive` of three streams | 13.46 (13.43-13.62) | 21.24 (21.14-21.76) | 16.79 (16.78-16.81) | 24.56 (23.98-24.85) | 29.15 (29.02-29.29) | 36.82 (36.81-36.84) |
| Baseline stand-in, files into an empty workspace | 14.75 (14.66-14.78) | 16.88 (16.77-17.42) | 25.95 (25.55-26.36) | 28.42 (27.70-28.48) | 39.70 (39.48-39.93) | 41.72 (41.44-42.01) |

Source: `h3.py restore <variant> <store> <runs>` and `baseline_restore <store> <runs>`; `restore.jsonl`. E and C ran five times on the fast and slow stores and the baseline three times. At 50 MB/s each ran twice, and the two chunk fetches once.

**What each restore read from the store.**

| Restore | Reads | Bytes |
|---|---|---|
| E, lazy, up to the build's end | 198 | 1,652,569,950, a quarter of the image |
| E bulk, and C chunks | 837 | 7,012,890,462, not compressed |
| C, three streams | 3 | 1,259,052,029, compressed |
| Baseline stand-in | 1 | 1,213,734,725, compressed |

**Lazy wins the first read and loses the build on a slow store.** The log was readable in 2 to 5 seconds on every store. The build needed 197 chunks, and the spike fetched them one at a time: 21.1 seconds of the 24.09 were fetches.

**The lazy path degraded gracefully.** At 50 MB/s no request failed and the guest saw no error. Each first touch of a chunk waits for 8 MiB at that rate, about 170 ms.

**Bulk speed is bytes over bandwidth.** At 50 MB/s the two chunk fetches took 140 seconds for 7.0 GB of plain chunks. The stream and the tar took 25 to 28 seconds for 1.2 GB of compressed data.

**The first flush after a bulk fetch costs five to six seconds here.** The fetch leaves 7 GiB dirty in the host's page cache. The guest's first flush then waits for it: at E's device reset, and at the guest's mount on C.

**The baseline stand-in is a floor.** It is one compressed tar stream, written by `tar` inside the guest. The shipped restore fetches sealed 8 MiB chunks, four at a time (`af_chunk_store/src/store.rs:30`), and imports files through the guest agent.

## Cold start, warm start and resume

Time from the harness's first step to the guest init's first serial line, and to the workspace mounted. Ten runs each, as median and p99. The p99 of ten runs is close to the slowest run.

| Start | E: init's first line | E: workspace mounted | C: init's first line | C: workspace mounted | Baseline: init's first line | Baseline: files present |
|---|---|---|---|---|---|---|
| Cold, fast store | 1.73, 1.78 (lazy) | 2.03, 2.13 | 6.31, 6.70 (chunks); 13.47, 13.56 (receive) | 11.23, 11.26; 13.54, 13.64 | 2.23 | 14.75 |
| Cold, slow store | 1.87, 1.89 (lazy) | 4.07, 4.09 | 13.25, 13.33 (chunks) | 15.52, 15.61 | 13.33 | 25.95 |
| Warm, everything local | 1.49, 6.71 | 1.54, 6.81 | 1.46, 1.48 | 1.54, 1.57 | 1.30, 1.87 | 1.36, 5.82 |
| Resume from a kept disk | as warm | as warm | 1.46, 1.49 | 1.51, 1.53 | as warm | as warm |

Source: `h3.py starts <cold|warm|resume> <variant> <store>`; `starts.jsonl`. The baseline's cold row is the median of its three restore runs, with no p99.

**Cold is where the designs differ.** A cold start on E is a boot, since nothing has to arrive first. On C and the baseline the workspace arrives first, or the guest boots and then unpacks it.

**Warm, the three are one boot apart.** Each took 1.3 to 1.5 seconds to its first line. The two high p99 values are each the first run after the image was fetched, which paid for the flush.

**What a warm start is on each.** On C it is a new writable snapshot of a local read-only one. It takes 17 ms before the jailer starts. On the baseline it is the image file where the last run left it.

On E it is the monitor on a complete local image. The spike's lazy disk cannot resume a part-filled cache, because its lists are not on disk. So E's warm row and its resume are the same measurement.

## Guest disk speed

`fio` 3.39 ran in the guest on the workspace drive, three boots for each design (`h3.py perf <design> fast 1 3`). Each cell is the median, then the lowest and highest run.

| Job | E, lazy disk | C, Firecracker on btrfs | Baseline, Firecracker on ext4 |
|---|---|---|---|
| Cold 4 KiB read of a block never served: median | 5,799 µs (5,668-5,865) | 1,384 µs (1,236-1,499) | 1,044 µs (1,044-1,089) |
| The same: p99 | 6,324 µs (6,193-6,389) | 1,925 µs (1,908-3,031) | 1,564 µs (1,499-1,613) |
| The same on the slow store: median and p99 | 110,624 and 110,624 µs | no store on its read path | no store on its read path |
| Sequential write, 1 MiB at depth 8 | 2,937 MiB/s (2,879-3,064) | 3,649 MiB/s (3,426-3,784) | 3,206 MiB/s (1,383-3,427) |
| Sequential read, 1 MiB at depth 8 | 3,630 MiB/s (3,489-3,767) | 4,311 MiB/s (4,248-4,334) | 3,010 MiB/s (2,844-4,171) |
| Random 4 KiB read, depth 16 | 38,923 each second (30,481-39,400) | 71,216 (62,442-74,421) | 76,453 (58,381-79,323) |
| Random 4 KiB write, depth 16 | 39,926 each second (37,583-40,203) | **6,958** (6,798-7,289) | 61,474 (57,202-63,144) |
| 4 KiB writes, each with a sync | 236 each second (209-244) | 112 (111-121) | 102 (95-105) |

**How to read it.** The cold read is 400 reads, one in each 8 MiB chunk that nothing had touched. The host's page cache is dropped first. On E each one fetches a whole chunk from the store, and on C and the baseline each one reads a cold disk.

The file jobs ran ten seconds each on a 768 MiB file with direct I/O in the guest. Both monitors go through the host's page cache, so these rows measure the monitor and the host file system more than the disk.

**C's random writes are a ninth of the baseline's.** Each 4 KiB overwrite is a new extent on btrfs. E sits between the two, and its backend finishes each request inline on one thread.

**A sync costs a disk flush on every design.** E's rate is double. Its backend calls `sync_data`, and what Firecracker calls was not read here.

The baseline's first write run was slow, at 1,383 MiB each second. Its vCPU threads used 12.7 seconds there against 2.7 in the other two, and the cause was not found.

### A stalled store, on E

The probe stopped the store's process for 12 seconds during a cold read (`h.py stall`). A second loop in the guest read one block of the root disk every 0.11 seconds.

Those root-disk reads stopped for 5.3 seconds, the spike's fetch timeout. The workspace read then failed with `I/O error, dev vdb, sector 491520`. One blocked fetch holds the only device thread, so every virtio device of that guest waits with it.

## Host processor time

| For each GiB | E | C | Baseline |
|---|---|---|---|
| Written by the guest: the monitor's device threads and kernel threads | 0.250 s (0.233-0.259) | 0.205 s (0.197-0.210) | 0.227 s (0.224-0.410) |
| Written by the guest: the monitor's vCPU threads | 0.097 s | 0.078 s | 0.082 s |
| Restored, lazy: the monitor's device threads and kernel threads | 0.57 s | no lazy path | no lazy path |
| Restored, chunks fetched in bulk: the fetching process and kernel threads | 2.42 s (2.22-2.46) | 2.31 s (2.16-2.34) | not measured |
| Restored, `curl`, `zstd -d` and `btrfs receive`, with kernel threads | no stream path | 3.28 s (3.17-3.31) | not measured |

Source: `/proc/<pid>/task/*/stat` around the sequential write job and the cold reads; `getrusage` of the restore's processes (`h.py cpu_restore <variant> 3`). A vCPU thread is one that runs the guest.

The write job rewrote one 768 MiB file about 40 times, so most of it never reached the disk. The three designs cost the same within a fifth.

The bulk fetch used four times the lazy path's processor time for each GiB. It ran eight threads against one, through the same client code.

## Our workspace shape: a sparse 16 GiB image

The image was `truncate -s 16G` and `mkfs.ext4`. The guest unpacked the 5 GiB workspace into it, deleted 2 GiB (`deps` and `.cargo`), then ran `fstrim` (`h3.py shape <design>`). Host bytes are `st_blocks` of the host file.

| | E, the cache file | C, on btrfs | Baseline, on ext4 |
|---|---|---|---|
| Empty, guest mounted | 25,165,824 bytes | 6,541,312 bytes | 140,828,672 bytes |
| After the 5 GiB workspace | 6,809,014,272 | 6,759,358,464 | 6,759,444,480 |
| After deleting 2 GiB in the guest | 6,809,014,272 | 6,759,358,464 | 6,759,444,480 |
| After `fstrim` in the guest | **4,483,014,656** | 6,759,358,464 | 6,759,444,480 |
| What `fstrim` said | `11.7 GiB trimmed` | `the discard operation is not supported` | `the discard operation is not supported` |
| Guest stopped, `fallocate --dig-holes` | not needed | 6,685,859,840 | 6,686,003,200 |
| Guest stopped, `e2fsck -fy -E discard` | not needed | **4,347,981,824**, exit 0 | **4,348,051,456**, exit 0 |
| Mount time, empty and filled | 0.094 s lazy; not run filled | 0.064 and 0.047 s | 0.050 and 0.048 s |

**Only what is written is allocated, on all three.** An empty 16 GiB workspace costs 6 to 141 MB. The mount takes under a tenth of a second.

**Space comes back online only on E.** BoxLite's block device offers discard, and the spike's backend punches holes in its cache. Firecracker 1.18.0 offers none (`discard_max_bytes` is 0), so on C and the baseline a delete frees nothing on the host.

**Offline, the space comes back on C and the baseline.** With the guest stopped, `e2fsck -E discard` took the image file from 6.69 GB to 4.35 GB. And btrfs's own use fell by 2.3 GB. Hole punching of zero blocks alone returned 73 MB, since deleted data is not zeroes.

### Overcommit

The workspace's 5.42 GiB of files cost 6.3 GiB on the host, a factor of 1.16. A workspace holding 2 GiB of files therefore costs about 2.4 GiB.

| On a 100 GiB volume | Workspaces of 16 GiB |
|---|---|
| Each reserves its full size | 6 |
| Each uses 2 GiB of files, nothing reserved | about 40 |

That is arithmetic from the measured factor. The run below shows what happens past it.

### A full volume

Two guests shared a 4 GiB volume. A neighbour rewrote one 512 MiB file while the other guest wrote until the volume filled (`h3.py enospc <design>`).

| | E, cache files on ext4 | C, on btrfs | Baseline, images on ext4 |
|---|---|---|---|
| Who saw the error | the monitor's backend, `No space left on device`; then the guest, 30 I/O errors | Firecracker, `StorageFull`; then the guest, 34 and 39 I/O errors in two runs | Firecracker, `StorageFull`; then the guest, 44 I/O errors |
| The filling guest's monitor | running | running | running |
| The neighbour | no errors; wrote on | **23 and 8 write errors; stopped writing; shut down in one run** | no errors; wrote on |
| Tasks in D, longest run of one-second samples | `virtio-worker` 3, `jbd2` 4 | `firecracker` 7 and 5 | `firecracker` 3, `jbd2` 3 |
| Host `dmesg` | nothing | nothing | nothing |
| After the filling workspace was deleted | the neighbour wrote 4.7 GB in 3 s | the next jail failed, `No space left on device`; space was back after a 10 s `btrfs subvolume sync` | the neighbour wrote 5.1 GB in 3 s |

**Nothing hung or wedged, on any design.** Every D state ended, no monitor died of it, and the file system stayed writable once space returned.

**On btrfs a full volume is every tenant's problem.** An overwrite needs a new extent. So a guest that only rewrites its own blocks fails too. On ext4 an overwrite of allocated blocks needs no new space.

**E has a failure of its own here.** A fetch must land in the cache. So on a full volume a guest's reads of absent chunks fail as well.

### What bounds it

| Bound | E | C | Baseline |
|---|---|---|---|
| The image's own size | yes | yes, times one plus the snapshots kept | yes |
| A quota for each workspace | ext4 or XFS project quotas, not tried | a btrfs quota group (qgroup), tried | project quotas, not tried |
| Admission | reserve each workspace's limit, or overcommit to a watermark | the same, and it must also count snapshots | the same |

**The qgroup held.** With `btrfs qgroup limit -e 1G` on the filling workspace, that guest took 34 I/O errors once it held 1 GiB of its own. The neighbour took none and wrote on, and the volume kept 1,198 MiB free.

The quota case kept no snapshots. Quota accounting over many snapshots was not measured.

## Ageing: 100 saves of small scattered changes

Each cycle overwrote 256 random 4 KiB blocks of one 128 MiB file, 1 MiB in all, then saved. The workspace was a fresh 16 GiB image. Reads were measured cold, before and after, with the host's page cache dropped.

| | E | C, btrfs snapshots | C, reflink copies on XFS |
|---|---|---|---|
| Sequential read of the file, before | 232.7 MiB/s | 876.7 MiB/s | 300.5 MiB/s |
| Sequential read of the file, after 100 saves | 231.0 MiB/s | **38.9 MiB/s** | **9.8 MiB/s** |
| Cold 4 KiB read, median and p99, before | 1,302 and 1,679 µs | 1,482 and 1,941 µs | 1,564 and 2,088 µs |
| Cold 4 KiB read, median and p99, after | 1,417 and 1,761 µs | 1,269 and 1,908 µs | 1,646 and 2,736 µs |
| Extents of the host file, before and after | 5 and 5 | 15 and 25,914 | 7 and 21,090 |
| Bytes sent for each save, median | 150,994,944, 18 chunks | 1,076,266 | 1,064,960 by extent diff |
| Bytes sent in 100 saves | 15,107,883,008 | 247,502,678 | 105,431,040 after the first |
| Guest held for each save, median and p99 | 100 and 103 ms | 72 and 159 ms | 255 and 409 ms |
| Host space for the 100 kept saves | 15.3 GB in the store, none on the host | 427 MB on the volume, 160 MB of it metadata | 208 MB on the volume |

Source: `python3 helpers/h3.py ageing e`, `ageing c` and `ageing x`; `ageing.jsonl`; `filefrag`; `btrfs filesystem usage -b`; `df`. The XFS volume was a loop device over a file, which slows it in absolute terms.

**C fragments, on btrfs and on XFS.** Copy-on-write gave each overwritten block its own extent. A cold sequential read of that file fell to a twenty-second of its first speed on btrfs and a thirtieth on XFS.

The floor is the disk's operation limit. At 38.9 MiB each second the guest was reading about 10,000 separate 4 KiB extents each second. A local disk with more operations to give would lose less.

The harm comes from the kept parent, not from keeping 100 of them. A save must leave one copy to diff the next against, and each later write to a shared block lands in a new extent. Random reads did not change.

Deleting the 100 snapshots took 25 seconds with `btrfs subvolume sync`, and the volume's use went back to its start. `btrfs filesystem defragment` would undo the fragmentation, and it would also unshare every kept snapshot's extents.

**E amplifies.** Scattered 4 KiB writes dirtied every 8 MiB chunk of the file, so each 1 MiB change sent 144 MiB. That is the write amplification the block-layer record measured, and the chunk size, decision D18 of M258_002, decides it.

## Noisy neighbour

Two guests ran on one volume. The victim read random 4 KiB blocks of its workspace, cold, for 15 seconds. The neighbour rewrote a 768 MiB file with 1 MiB direct writes at depth 32.

| Victim's 4 KiB read | E: median, p99 | E: disk writes | C: median, p99 | C: disk writes |
|---|---|---|---|---|
| Alone | 1,368 and 1,744 µs | 0 MiB/s | 1,351 and 2,801 µs | 0 MiB/s |
| Neighbour writing | 1,187 and 1,695 µs | 163.7 MiB/s | 1,318 and 1,908 µs | 157.8 MiB/s |
| Neighbour capped at 50 MiB/s | 1,171 and 1,662 µs | 49.8 MiB/s | 1,318 and 1,892 µs | 45.2 MiB/s |

Source: `h3.py noisy e` and `noisy c`; disk writes are sectors written in `/proc/diskstats` over the victim's 15 seconds.

The storm did not move the victim's p99 on either design. This volume had 6,000 operations each second to give, and the two guests used far fewer.

**Both designs can cap a guest, and both caps held.** C used Firecracker's own `rate_limiter` on the workspace drive. E's monitor has none, so the cap was the kernel's: `io.max` with `wbps` on a cgroup holding the monitor.

The baseline is the same Firecracker and takes the same limiter. It was not run a third time.

## Density and memory

Six guests of 2,048 MiB ran at once on each monitor. Each then filled 1,700 MiB of its own memory (`h3.py density e` and `density c`; `VmRSS` in `/proc/<pid>/status`).

| | E | C and baseline (Firecracker) |
|---|---|---|
| Monitor's resident memory, guest idle, median of 6 | 126,304 kB | 121,764 kB |
| Monitor's resident memory, guest full, median of 6 | 1,872,324 kB | 1,867,684 kB |
| Host `MemAvailable`: before, six idle, six full | 21.07, 20.27, 9.77 GB | 20.93, 20.27, 9.77 GB |
| Backend process beside the monitor | none | none |

The two monitors cost the same. A guest costs what it touches, about 0.12 GiB idle and its whole 2 GiB when it uses it. Neither design adds a second process to a guest.

**Fourteen 2 GiB guests fit in this instance's 30.8 GiB** (`MemTotal` 32,322,284 kB). Full, they take 28 GiB and leave 2.8 GiB for the host, the runner and the page cache. Admission should refuse the fifteenth, which would leave 0.8 GiB.

That count assumes no memory overcommit. This run's store sat in memory and held 9 GiB, which is why `MemAvailable` began at 21 GB.

**File data is cached twice on every design.** A guest read about 0.8 GiB of files through its own page cache. The evidence is `h3.py dcache e` and `dcache c`, and `fincore` on the host file.

| After the guest cached 0.8 GiB | E | C and baseline |
|---|---|---|
| Guest's page cache | 828,024 kB | 827,400 kB |
| Monitor's resident memory, before and after | 234,856 and 1,080,672 kB | 228,264 and 1,072,040 kB |
| Host page cache holding the same file, before and after | 159 and 1,795 MB | 11 and 1,336 MB |

The guest's copy is inside the monitor's memory, and the host keeps a second copy that it can drop under pressure. E's host copy is larger because a fetch brings a whole 8 MiB chunk. Firecracker has no direct I/O mode; E's backend is ours, so it could open the cache with one.

## Upload cost

Bytes and requests for each save and restore, from the store's own counters and the runs above.

| | E, 8 MiB chunks | C, one compressed stream | Baseline stand-in, one compressed tar |
|---|---|---|---|
| Full save | 817 writes, 6,845,117,962 bytes | 1 write, 1,210,707,934 bytes | 1 write, 1,213,734,725 bytes |
| Save after a 1 MiB change | 8 writes, 58,734,090 bytes | 1 write, 1,053,531 bytes | 1,054,720 bytes of files |
| Save after the build | 45 writes, 369,112,926 bytes | 1 write, 47,290,564 bytes | not measured |
| Save after 1 MiB of scattered writes | 19 writes, 151 MB | 1 write, 1,076,266 bytes | not measured |
| Restore, to the build's end | lazy: 198 reads, 1,652,569,950 bytes; bulk: 837 reads, 7,012,890,462 bytes | 3 reads, 1,259,052,029 bytes | 1 read, 1,213,734,725 bytes |

E's writes count each chunk and one manifest. Compressed one by one with `zstd -3`, E's three saves fall to 1,206,768,089, 4,279,653 and 73,928,756 bytes.

**Compression decides the cost, on every design.** This workspace compressed to between a fifth and a sixth of its size. The shipped chunk store sends 8 MiB of plaintext, sealed and not compressed: `grep -rln "zstd\|lz4\|compress"` over `af_chunk_store/src` lists no file.

**A fleet-day, as a formula.** Take one full save, 49 saves the size of the one after the build, and 2 restores. Those three counts are an assumption, and nothing here measured a fleet's day.

| For one fleet-day | E, chunks as sent | E, chunks compressed | C, compressed streams |
|---|---|---|---|
| Bytes written | 24.9 GB | 4.8 GB | 3.5 GB |
| Write requests | 3,022 | 3,022 | 50 |
| Bytes read by 2 restores | 3.3 GB lazy, 14.0 GB bulk | about a fifth of that | 2.5 GB |
| Read requests | 396 lazy, 1,674 bulk | the same | 6, more as the chain grows |

`unverified:` R2 charges for stored bytes and for requests, and nothing for egress, as its price list read when this model was trained. Storage is $0.015 for each GB-month, a million writes cost $4.50 and a million reads $0.36. Cloudflare's price page on the day settles it.

At those prices one fleet-day of E's uncompressed saves, kept a month, costs $0.37 to store and $0.014 in write requests. Compressed, or on C, the same month costs about $0.07 and $0.05. Requests are a rounding error beside storage.

## Design E: the lazy backend and its patch

**An R2-like lazy disk can live in the monitor behind `DiskBackend`.** The spike's backend is 296 lines. It booted our guest, served restores and saves, and passed the correctness run below.

**What had to change in BoxLite.**

| Change | Size | Why |
|---|---|---|
| `src/vmm/src/virtio/blk/lazy.rs`, new | 296 lines | the backend has to sit inside the crate, since `DiskBackend` and its request types are `pub(crate)` (`backend.rs:78`) |
| `src/vmm/src/virtio/blk/mod.rs` | 13 lines added, 8 removed | `add_disk` builds the imago backend itself (`mod.rs:67`); the patch looks a block ID up in a registry first |
| `src/vmm/src/lib.rs` | 8 lines added | a public `spike` module, so a caller can install a disk and ask for a save |
| Guest kernel | 2 lines in `guest.config` | see below |

Source: `git diff --stat` in the patched checkout, and `wc -l`.

That patch is the smallest one that works, and it is a hack. A clean seam makes 13 `pub(crate)` items public and passes a boxed backend from `Vm::new` down to `add_disk`. `EventSource`, which a backend must return, exposes `mio` in the public interface (`virtio/mod.rs:114-116`).

Either way we carry a patched copy of `boxlite-vmm`, 19,081 lines, until upstream takes the seam. `boxlite-hypervisor`, 8,627 lines, can stay unpatched. In the 30 days to Nov 27, 2026, 30 commits touched the two crates (`git log --since=2026-10-28 --oneline -- src/vmm src/hypervisor | wc -l`).

**Our pinned guest kernel does not boot on this monitor.** The monitor describes its devices with a multiprocessor (MP) table and `virtio_mmio.device=` arguments (`src/vmm/boot/kernel.config:5,23`). Firecracker's Continuous Integration (CI) configuration, which `guest.txt` pins, sets neither option.

```
[    1.205086] VFS: Cannot open root device "/dev/vda" or unknown-block(0,0): error -19
[    1.212677] Kernel panic - not syncing: VFS: Unable to mount root fs on unknown-block(0,0)
```

With `CONFIG_X86_MPPARSE=y` and `CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES=y` added, the same kernel booted on both monitors. Every number in this record is from that kernel.

**What the monitor lacks that the spike ran into.**

- **No pause for a guest with devices.** `VmControl::request_pause` answered `Err(Control { operation: "request_pause", reason: UnsupportedDevice })` (`lifecycle.rs:153-158`). A save therefore cannot stop the guest; the spike's save holds the disk's lock instead.
- **One device thread.** Every virtio device of a guest runs on one `virtio-worker` thread (`virtio/worker/shared.rs:276-322`). A fetch that blocks inline stops the guest's other disks too, as the stall probe below measures.
- **No asynchronous backend exists yet.** The trait has a pending path, but upstream's only backend finishes inline. A device reset with a request in flight is fatal (`virtio/blk/device.rs:283-289`).
- **A reset flushes the backend.** A device reset calls `flush` (`device.rs:291-292`), and the spike's flush syncs the cache file. After a bulk prefetch the guest's kernel reached its disks six seconds late, which fits a sync of 7 GiB.
- **No tap device.** Its network device speaks to a gvproxy Unix stream (`devices/net.rs:4`). `grep -rn "TUNSETIFF\|/dev/net/tun" src/vmm/src` finds nothing, so our tap and `nf_tables` egress path has no place to attach.
- **No rate limiter and no seccomp filter.** `grep -rln seccomp src/vmm src/hypervisor` lists one README.
- **No static build.** `cargo build --target x86_64-unknown-linux-musl` fails with three errors in `boxlite-hypervisor` (`kvm/kick.rs:54`, `kvm/kick.rs:116`, `kvm/vcpu.rs:464`). The stock jailer's chroot therefore needs the loader, `libc` and `libgcc_s` copied in.

**What the spike's backend does not do.** It keeps the present and dirty lists in memory. So a killed monitor's cache cannot be reused. It fetches one chunk at a time with no read-ahead, verifies only a chunk's length, and neither seals nor compresses.

A save uploads while it holds the lock. A production backend needs copy-on-write of chunks under upload and a fetch pool on the pending path. It also needs retries, and the lists written to disk in a safe order.

## Design C: incremental uploads and cross-host restore

**Both forms give an incremental upload.**

| Form | What it sent for the 1 MiB change | What it needs |
|---|---|---|
| `btrfs send -p <parent> <snapshot>` | a 1,120,802 byte stream | btrfs on both hosts, `btrfs receive` as root, and every earlier stream on the receiving side |
| A FIEMAP extent diff of two reflink copies | 1,118,208 changed bytes in 10 ranges | a file system with reflink; the ranges go into our own chunk store and manifests |

The extent diff does not need btrfs. On XFS, `cp --reflink=always` of the same image took 21.1 and 23.3 ms. The diff after a 1 MiB change found exactly 1,048,576 bytes in 5 ranges (`h3.py xfs`, xfsprogs 6.13.0).

XFS fragments under it as btrfs does, as "Ageing" shows.

**A cross-host restore is a full copy before the boot.** Firecracker reads the image file itself. A block that has not arrived yet would read as zeroes, and nothing would tell the guest.

Nothing in the kernel makes a read of a hole wait for a download. The things that do are ublk, a network block device and a Filesystem in Userspace (FUSE) file. Each is a userspace server on the kernel's I/O path again.

So C has two restores, and both were measured.

- **Receive the streams.** `btrfs receive` takes the full stream and each increment in order, then a writable snapshot goes into the jail. A restore of save N reads N streams unless a later save was sent in full.
- **Fetch chunks in parallel.** Eight connections write 8 MiB objects straight into the jail's subvolume, with no snapshot afterwards. This is the same bulk fetch E's prefetch does.

**What makes C's restore shorter without making it lazy.** Fetch in parallel and into place, and compress what is stored. Keep the last snapshot on the host that made it, where a restore is a 6 ms snapshot and a 1.5 second boot.

**Three things C does to the host that E and the baseline do not.**

- **A snapshot reads cold.** A snapshot or reflink copy is a new file to the page cache. After a restore, C's build took about 7.5 seconds where E's and the baseline's took 2 to 3, on this network disk.
- **A full volume fails every guest.** On btrfs an overwrite needs new space. The neighbour's guest died of write errors when another guest filled the volume, as "A full volume" below shows.
- **Small scattered writes fragment the image.** The ageing run measured a cold sequential read at a twenty-second of its first speed.

## Architecture and control

**What each design asks of a runner host.**

| | E | C | Baseline |
|---|---|---|---|
| File system for workspaces | any; ext4 here | btrfs for snapshots and streams, or XFS or btrfs for the reflink form | any; ext4 here |
| Kernel modules | `kvm`, `kvm_intel` | `kvm`, `kvm_intel`, and `btrfs` or `xfs`; Debian 13's cloud kernel ships all three | `kvm`, `kvm_intel` |
| Packages | none | `btrfs-progs` 6.14 or `xfsprogs` 6.13.0 | none |
| Binaries | a second monitor, built by us from a patched crate | the pinned Firecracker and jailer | the pinned Firecracker and jailer |
| Guest kernel | a second build with two more options | the pinned build | the pinned build |
| Root on the host, beyond the runner and the jailer | none | the btrfs commands | none |
| Upkeep | the patch against 30 upstream commits a month; our own seccomp filter and backend | the file system's free space, fragmentation and snapshot count | none added |

**Moving parts.**

| | E | C | Baseline |
|---|---|---|---|
| Processes for each guest | one monitor, with the disk backend and its store client inside | one Firecracker; a `btrfs send` for the length of an upload | one Firecracker; the guest agent's walk inside the guest |
| Processes for each host | the runner | the runner; `btrfs receive` during a restore | the runner |
| Kernel pieces | KVM | KVM and btrfs, or XFS for the reflink form | KVM |
| Host file system | any | btrfs for snapshots and streams; XFS or btrfs for reflink and extent diffs | any |
| Daemons | none | none | none |
| Guest kernel | two options added to the pinned configuration | the pinned one | the pinned one |

**Who owns each byte.**

| Step | E | C | Baseline |
|---|---|---|---|
| A guest write | the monitor copies it into the cache file through the host's page cache | Firecracker writes it into the image through the host's page cache; btrfs places it in a new extent | Firecracker writes it into the image through the host's page cache |
| What changed since the last save | a list in the monitor's memory, one flag for each 8 MiB chunk | btrfs's own extent tree; a snapshot pins the old version | the guest agent's record of each path's identity |
| A save | the monitor reads dirty chunks from the cache and sends them | the kernel streams changed extents, or the runner reads them from an extent diff | the guest agent copies changed files to a host spool, and the runner sends them |
| A restore | the monitor fetches a chunk when the guest first touches it | the runner writes the whole image before the boot | the runner stages every file, and the guest agent imports them |

**What we can observe.**

| | E | C | Baseline |
|---|---|---|---|
| Dirty data | the spike's `stats` call: chunks present, dirty and fetched | a FIEMAP diff of two files | the walk's list of changed files |
| Space for each workspace | `stat` blocks of the cache file | `stat` blocks, and `btrfs qgroup show` once quotas are on | `stat` blocks of the image |
| I/O errors | the backend's own error path, ours to log | Firecracker's log line for each failed request | Firecracker's log line |

**What we can control.**

| | E | C | Baseline |
|---|---|---|---|
| Throttling | `io.max` on the monitor's cgroup, measured; a limit in the backend would be ours to write | Firecracker's `rate_limiter`, measured, and `io.max` | the same as C |
| Space bound | the image size; admission; ext4 or XFS project quotas, not tried | the image size; admission; a qgroup limit, measured | the image size; admission |
| Giving space back | the guest's `fstrim`, measured | offline only: Firecracker 1.18.0 offers the guest no discard | the same as C |
| Cancelling a restore | drop the monitor; the guest never saw the absent chunks | kill `btrfs receive` and delete the partial subvolume, measured | stop the import; the workspace must be emptied |
| Evicting local data | not built: the spike cannot drop a chunk it has fetched | delete a snapshot | none to evict |
| Pausing the guest | not available with devices at this revision | Firecracker's pause, measured | Firecracker's pause |

**Code that would be ours to carry.**

| | E | C | Baseline |
|---|---|---|---|
| Ours to write | the backend, grown from 296 lines: a fetch pool, copy-on-write under upload, lists kept on disk, retries, sealing | a snapshot and diff step in the runner; a restore that fetches chunks in parallel | none, it ships |
| Ours to keep in step with upstream | a patched `boxlite-vmm`, 19,081 lines, 30 commits a month; a seccomp filter; a tap device or a new egress path; a static build | none: stock Firecracker, stock btrfs-progs | none |
| Host work | a second monitor binary and a second guest kernel build | a new file system on every runner host | none |

The spike's harness for C was shell commands: `btrfs subvolume snapshot`, `btrfs send`, `btrfs receive` and `cp --reflink`. Its extent diff was 40 lines of Python over one `ioctl`.

## Security hardening

**The privilege each monitor ran with**, read from `/proc/<pid>/status` while a guest idled (`h3.py privs`).

| | Firecracker under the jailer: C and baseline | BoxLite's monitor as the harness ran it | BoxLite's monitor under the stock jailer |
|---|---|---|---|
| User and group | 60001 | 0 | 60001 |
| Effective capabilities | none | all (`000001ffffffffff`) | none |
| `NoNewPrivs` | 1 | 0 | 0 |
| Seccomp | filter mode, 1 filter | off | off |
| Root | the jail, after `pivot_root` | the host's | the jail, with its loader and libraries copied in by hand |

**The stock jailer can launch BoxLite's monitor, and the guest reached its idle marker there.**

The jailer gave it the user, the empty capability set and the jail. The seccomp filter and `NoNewPrivs` are Firecracker's own work, so E has neither until we write them.

**Other privileged steps.** The runner already runs as root, since `deploy/baremetal/agentsfleet-runner.service` names no `User=` (line 105). C's snapshot, send and receive ran as root from the harness, and E and the baseline add no privileged process.

**One hostile guest for each design** (`h3.py hostile`). It ran 20 seconds of random reads and writes of 512 bytes to 4 MiB on raw `vdb`, at depth 128 from four jobs. It then ran 15 seconds of random discards of 4 KiB to 64 MiB, then a write across the end of the disk.

| | E | C | Baseline |
|---|---|---|---|
| Monitor at the end | running | running | running |
| Host `dmesg` | nothing new | nothing new | nothing new |
| Tasks in D, longest run of one-second samples | `virtio-worker` 2; a writeback thread 17 | `firecracker` 2; a btrfs writeback thread 4 | `firecracker` 9; a writeback thread 24 |
| Monitor's peak resident memory, 4 GiB guest | 2,441,024 kB | 2,395,044 kB | 2,388,904 kB |
| Random I/O the guest got | 588 MiB/s read, 621 MiB/s written | 617 and 645 MiB/s | 858 and 890 MiB/s |
| Discard storm | accepted; the cache file ended at 4 KiB allocated | refused: the drive offers no discard | refused |
| Write across the end of the disk | the guest's kernel wrote one sector and refused the rest | the same | the same |
| Host file afterwards | 4 KiB, 1 extent | 8,345,387,008 bytes, 5,879 extents | 8,513,765,376 bytes, 281 extents |
| Volume use | not measured | 8.04 GB to 17.77 GB; metadata 9.6 MB to 22.6 MB | not measured |

Every D state here ended with the workload. A thread waiting on a disk write is in D, and the hung-task detector stayed silent.

**What a guest can reach on the host through the disk path.**

- **Crash or wedge the host.** The hostile guest did neither on any design.
- **Another tenant's data.** Each guest has its own file, and BoxLite refuses a request past the disk's size (`virtio/blk/request.rs:222,234`). `unverified:` Firecracker's own bound was not re-read; `src/vmm/src/devices/virtio/block` at v1.18.0 settles it.
- **A request the guest's kernel would refuse.** This run could not send one. It needs a kernel module, and our guest kernel builds none (`# CONFIG_MODULES is not set`).
- **Host space.** A guest can fill its image to its full size, and no further. On C, random writes replaced extents that the parent snapshot still held, so 8 GiB of writes cost the volume 9.7 GB.
- **Host memory.** No monitor grew past the guest's own memory, and no memory cgroup was set. Both monitors write through the host's page cache, so a guest can dirty host memory up to the kernel's limits.
- **Kernel metadata, C only.** A tenant chooses its write pattern, and so the shape of btrfs's extent tree. The ageing run turned 100 MiB of writes into 25,914 extents and 160 MB of metadata.

**Where tenant data sits unencrypted on the host.**

| | E | C | Baseline |
|---|---|---|---|
| While the guest runs | the cache file | the image, and each kept snapshot | the image |
| During a save | nothing more | the stream in a pipe | the spool of changed files |
| During a restore | the cache file | the received subvolumes, then the image | the stage of every file, then the image |
| After the guest ends | until the cache is deleted | until the subvolume and its snapshots are deleted; btrfs frees the space later | until the image is deleted |

The spike sealed nothing. In production each design seals what it uploads, and E would hold the keys and the store's links inside the process the guest attacks.

**Attack surface added.**

- **E.** The device model faces the guest with no seccomp filter. The store client, and later the cipher, run in that same process.
- **C.** `btrfs receive` is a root process that parses a stream fetched from the store, so the stream must be opened and checked first. The reflink form with an extent diff needs no `receive` and no stream parser.
- **Baseline.** Nothing new: the guest agent's protocol and the host stage are what M258 ships.

## How each would fail us in production

### Design E

1. **A stalled store stops every disk of the guest.** The store stopped during a cold read. The guest's reads of its own root disk stopped for 5.3 seconds, the fetch's timeout. They had been 0.11 seconds apart, and the workspace read then failed with `I/O error, dev vdb` (`h.py stall`).
2. **A save holds the disk for its upload.** A full save held it 4.0 seconds against a store on loopback. At 100 MiB each second that is 65 seconds.
3. **Small writes cost whole chunks.** A 1 MiB file sent 56 MiB, and 1 MiB of scattered writes sent 144 MiB, on every save.
4. **Lazy does not finish a build sooner on a slow store.** One fetch at a time made the build end at 24.1 seconds. That is behind a bulk restore's 17.9.
5. **A killed monitor forgets what it had.** Which chunks were present and dirty lived in its memory. Work since the last save is on the host's disk and cannot be used.
6. **A full host volume fails the guest's reads.** A fetch has to land in the cache first, and the backend answered `No space left on device`.
7. **Our pinned kernel does not boot.** E needs a second guest kernel build, kept in step with the first.
8. **The guest-facing process has no seccomp filter and holds the store client.** Both are ours to fix before a tenant runs on it.
9. **No tap device.** The egress plan we enforce with `nf_tables` on a tap needs a new path.
10. **No pause.** A guest with devices cannot be paused at this revision. A save can hold the disk, and it cannot stop the guest.

### Design C

1. **A full volume fails every guest on it.** The neighbour's guest took 23 write errors and shut down. Yet it was only overwriting its own blocks. On ext4, under E and the baseline, the neighbour took none.
2. **Deleted space does not come back at once.** Seconds after the full-volume case deleted both workspaces, the next jail failed to copy its monitor: `No space left on device`.
3. **The image fragments.** A cold sequential read fell from 877 to 39 MiB each second after 100 small saves. Fixing it with a defragment unshares every snapshot.
4. **A restore is the whole image, every time.** It also needs every stream since the last full one, in order. One missing stream ends the chain.
5. **The guest cannot give space back.** Firecracker 1.18.0 offers no discard. So a deleted file stays allocated on the host until the image is trimmed offline.
6. **A snapshot under writes takes a third to a half of a second.** Its time follows the guest's unflushed data, which a tenant controls.
7. **`btrfs receive` is a root parser of remote bytes.** A stream must be opened and checked before it runs. A killed receive leaves a partial subvolume to delete.
8. **Every runner host needs a new file system.** The dev host is ext4 on a mirror today.
9. **Kept snapshots cost metadata.** One hundred of them held 160 MB of it, and deleting them took 25 seconds.

### Baseline

1. **It needs the guest.** The save is a walk by the guest agent. A guest that is wedged or hostile cannot be saved from outside.
2. **The pause grows with the tree, not with the change.** The walk took 0.31 seconds over 254,978 entries when warm. It took 8.2 seconds when cold.
3. **A full save reads everything.** It took 42 seconds here with the workspace frozen.
4. **A restore is every file, every time.** Uncompressed, this workspace is 6.1 GB. That is 123 seconds of download at 50 MB/s before any file is written.
5. **A large file with scattered changes is sent by the chunk.** This run did not measure it.

## What this run did not measure, and what it got wrong first

- **R2 itself.** The store was a directory behind a local server. The slow store's 30 ms and 100 MiB each second, and the 50 MB/s cap, are assumptions.
- **The shipped file save.** `agentsfleet-guest` was not built. The baseline rows are a tar stream standing in for the guest agent's walk, spool and import, with no sealing.
- **Sealing.** No design sealed or checked what it stored, so the cipher's cost is in none of the numbers.
- **A guest network.** No guest had one, so E's missing tap device was read from source and not run into.
- **A request past the disk's end.** The guest's kernel refuses to send one, and this guest cannot load a module.
- **Memory limits.** No monitor ran in a memory cgroup. So how far a guest can push the host's page cache was not bounded or measured.
- **Local disks.** Both volumes were network disks capped at 600 MiB each second. A runner host's own disks would shorten every flush and cold read here.
- **Quota accounting at scale.** The qgroup run kept no snapshots.
- **Kernel-thread time.** The sum drops a thread's time when the thread exits, and one sample went negative. Treat the kernel's share of processor time as a lower bound.

**Asked for and cut short.**

- The baseline's cold start ran three times, inside its restore runs, not ten.
- The two bulk chunk restores at 50 MB/s ran once each, at 145 seconds a run.
- The noisy-neighbour and ageing runs did not run a third time for the baseline. It is the same Firecracker as C, on ext4.
- C's `btrfs receive` cold start ran on the fast store only. Its restore rows cover the slow store.

**Two corrections made during the run.** The first C restore rows left out the jail's setup, which hid a seven-second flush behind a snapshot. Those 20 rows were set aside, and C's restores were run again with the setup counted and the chunks fetched into place.

The first baseline correctness run lost its stream's length to a missing `/dev/fd` in the eval guest. The guest's init was fixed and the run repeated.

**The first instance was lost.** AWS reclaimed the spot instance after 22.5 minutes, at 04:37 PM UTC, with `instance-terminated-no-capacity`. The second instance was on-demand, and every number above is from it.

## Cost and cleanup

| What | From, to, UTC on Nov 28, 2026 | Rate | Cost |
|---|---|---|---|
| `c7i.4xlarge` spot, `ap-south-1c`, reclaimed by AWS | 04:14:38 PM to 04:37:09 PM | $0.2515 an hour | $0.09 |
| `c7i.4xlarge` on-demand, `ap-south-1a` | 04:40:08 PM to 07:03:30 PM | $0.714 an hour | $1.71 |
| Two gp3 volumes for each, 80 and 100 GiB at 6,000 operations and 600 MiB each second | 2.76 hours | $0.129 an hour | $0.36 |
| One public address | 2.76 hours | $0.005 an hour | $0.01 |
| Total | 2 hours 46 minutes of the 6-hour cap | | about $2.17 |

The rates are from `aws ec2 describe-spot-price-history` and `aws pricing get-products` on the day. `unverified:` the cost is those rates times the run times; the bill settles it.

The spot instance went first because the task asked for spot. After AWS reclaimed it, the second launch was on-demand, the task's stated fallback.

**Everything the run made in AWS is gone.**

| Resource | Check | Deciding output |
|---|---|---|
| Second instance, `i-088a43f7a4101a252` | `aws ec2 describe-instances --instance-ids` | `terminated`, `User initiated (2026-11-28 19:03:30 GMT)` |
| First instance, `i-08e5f369f7d018dc6` | the same, at 04:38 PM and again at the end | `terminated`, `Server.SpotInstanceTermination`; no longer listed at the end |
| Its spot request | `aws ec2 describe-spot-instance-requests` | `closed`, `instance-terminated-no-capacity` |
| Volumes | `aws ec2 describe-volumes --volume-ids` for both of the second instance's; `--filters Name=tag:owner,Values=agentsfleet` | `InvalidVolume.NotFound` twice; an empty list |
| Key pair | `aws ec2 describe-key-pairs --filters Name=key-name,Values=<name>` | 0 |
| Security group | `aws ec2 describe-security-groups --filters Name=group-name,Values=<name>` | 0 |
| Any instance tagged `owner=agentsfleet` and not ended | `aws ec2 describe-instances` with state filters | 0 |

The group allowed port 22 from this Mac's public address only. The address changed once during the run, and the old rule was removed when it was noticed.
