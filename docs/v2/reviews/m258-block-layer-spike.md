# M258_002 §5 spike: three block layers serve a Firecracker data drive

**Date:** Nov 27, 2026: 06:04 PM to 07:17 PM, Coordinated Universal Time (UTC), by the host's clock

**Host:** `zombie-dev-worker-ant`, the dev runner host

**Approved by:** Indy, Nov 27, 2026: "can you go to the fable step?", as the agent that started this run relayed it. The spec's Discovery also records "Dev host access: yes go ahead".

**Scope:** Dimension 5.1, test `the_block_layer_spike_measures_three_ways_to_serve_a_drive` (manual). Every file the spike made lived under `/root/m258` on the dev host, and that directory is deleted. `afr_volume` was not built.

## Verdict

ublk can serve, so ublk stays the build target. No other way won, so the choice of block layer does not go back to Indy.

ublk was the only way that re-attached under a running guest after its server took `SIGKILL`. The guest froze for the outage, the server came back in 109 to 115 ms, and the synced file read back in the same guest. On vhost-user-blk and on the drive file served through Filesystem in Userspace (FUSE), the synced file read back only after a fresh guest boot.

The record changes how `afr_volume` is built in five ways, listed under "What the build must carry". The largest is the host's own cache of the ublk device. A rewind served the newer generation until the host dropped that cache.

One choice does go to Indy, the chunk size (D18). At 8 MiB, a new 1 MiB file dirties 40 MiB of chunks, and 400 KiB of scattered overwrites dirty 576 MiB. The data under "Write amplification" favours 1 MiB or smaller.

## Host and versions

| Piece | Version | Source |
|---|---|---|
| Host kernel | `6.12.111+deb13-amd64`, Debian 13 | `uname -r`; `/etc/os-release` |
| Host hardware | Xeon D-1521, 8 threads, 31 GiB, two solid-state drives mirrored as `md3`, ext4 | `lscpu`; `free -g`; `lsblk -o NAME,SIZE,TYPE,ROTA`; `/proc/mounts` |
| Monitor and jailer | Firecracker v1.18.0 and Jailer v1.18.0 in `/usr/local/bin`, SHA-256 `b33f46cd…` and `ddadbaa1…` | `firecracker --version`; `jailer --version`; `/usr/local/lib/agentsfleet/guest.json` |
| Guest kernel | 6.18.65, `/usr/local/lib/agentsfleet/vmlinux`, SHA-256 `8d0889d7…`, read and never changed | `uname -r` in the guest; `guest.json` |
| Guest | a Debian 13 `minbase` tree as an ext4 image on `vda`, read-only; fio 3.39, e2fsprogs 1.47.2, util-linux 2.41.5, OpenSSH 10.0p1 | `mmdebstrap --variant=minbase`; `dpkg --root=guestroot -l` |
| ublk server | rublk 0.2.18 on libublk 0.4.8, crate SHA-256 `578b3b29…` and `21224628…` | `sha256sum -c` on both crate files; `rublk --version`; rublk's `Cargo.lock` |
| ublk server, second | libublk 0.4.8's own `examples/loop.rs`, unmodified | the same crate file |
| vhost-user-blk backend | `qemu-storage-daemon` 10.0.13, Debian `1:10.0.13+ds-0+deb13u1`, already on the host in `qemu-utils` | `qemu-storage-daemon --version`; `dpkg -S` |
| FUSE server | libfuse 3.17.2's `example/passthrough_hp.cc`, SHA-256 `16864ce3…`, linked to the host's libfuse3 3.17.2 | `sha256sum -c`; `pkg-config --modversion fuse3` |
| Rust toolchain | rustc 1.100.0 from rustup, kept inside the builder tree | `rustc --version` |
| Builder | a Debian 13 tree made by mmdebstrap 1.5.7 and entered with bubblewrap 0.12.0 | `mmdebstrap --version`; `bwrap --version` |

Debian 13's own rustc 1.85.1 could not build libublk's locked examples. Cargo refused with "home@0.5.12 requires rustc 1.88".

rublk is licensed `GPL-2.0-or-later` (its `Cargo.toml:33`), so the spike ran it as a program only. libublk is `MIT OR Apache-2.0`, and `afr_volume` builds on libublk alone.

## What every way shared

Each way served one sparse 8 GiB file, `/root/m258/run/workspace.img`, made with `truncate -s 8G`. A fourth run attached the same file directly, as the engine does today. That run is the control.

The guest booted the way the engine boots it. The jailer ran the monitor as its own user in a chroot and a bound network namespace, from a configuration file with no API socket:

```
jailer --id spike --exec-file /usr/local/bin/firecracker --uid 600300001 --gid 600300001 \
  --chroot-base-dir /root/m258/run/jail --netns /root/m258/netns -- --config-file /config.json --no-api
```

The guest had 2 virtual processors and 2048 MiB. The data drive was `vdb` with `cache_type` `Writeback`, as `afr_engine_firecracker/src/machine.rs` sets it. The spike set no rate limiter, where the engine sets 200 MiB each second by default (`afr_cgroup/src/cgroup/mod.rs:75`).

The namespace was made with `unshare --net=/root/m258/netns true` and held one tap, `tap0`, at `172.16.0.1/30`. The host drove the guest over Secure Shell (SSH) inside that namespace. The guest formatted the drive with `mkfs.ext4 -q -E lazy_itable_init=0,lazy_journal_init=0 /dev/vdb`.

## Setup per way

### ublk

The host needed the module loaded, a server, and a device node in the jail:

```
modprobe ublk_drv
rublk add loop -f /root/m258/run/workspace.img -n 0 -r --foreground
mknod <jail>/ublk b 259 0 && chown 600300001:600300001 <jail>/ublk
{"drive_id":"workspace","path_on_host":"/ublk","is_root_device":false,"is_read_only":false,"cache_type":"Writeback"}
```

`rublk list` showed one queue of depth 128, direct input and output (I/O) on the file, and flags `0x4a`. `-r` sets `UBLK_F_USER_RECOVERY` (rublk `src/args.rs:173`). The monitor opened the device as an ordinary drive path, as it opens the toolbox's loop device.

The run with no recovery flag used `ublk-loop-example add -f workspace.img -n 0 --foreground --async`. `rublk list` showed that device with depth 64 and flags `0x42`.

A runner host needs four things for this way:

- `ublk_drv` loaded at boot. Debian 13 ships it as a module and does not load it.
- `/dev/ublk-control`, which is `crw------- root root`. The spike's server ran as root.
- A device number for each sandbox. The numbers are host-wide, and `/dev/ublkbN` appears on the host for each.
- libublk's run directory. libublk 0.4.8 creates `/run/ublksrvd` with mode `0777` for each device's JSON file (`src/ctrl.rs:549-551`, `:2495`). `ls -la` showed it as `drwxrwxrwx root root`.

### vhost-user-blk

Firecracker 1.18 takes a vhost-user-blk drive as a socket path in place of a file path. The backend made its socket inside the jail:

```
qemu-storage-daemon \
  --blockdev driver=file,node-name=ws,filename=/root/m258/run/workspace.img,cache.direct=on,aio=io_uring,discard=unmap \
  --export type=vhost-user-blk,id=ws,node-name=ws,addr.type=unix,addr.path=<jail>/vub.sock,writable=on
chown 600300001:600300001 <jail>/vub.sock
{"drive_id":"workspace","socket":"/vub.sock","is_root_device":false,"cache_type":"Writeback"}
```

A runner host needs no kernel module for this way. It needs one backend process and one socket per drive.

Firecracker's own page for the feature, `docs/api_requests/block-vhost-user.md` at v1.18.0, sets four limits:

- The feature is a developer preview. The monitor logged `[DevPreview] vhost-user-blk device is in development preview.` at every boot, and the release policy says such features "should not be used in production".
- The monitor backs guest memory with a shared `memfd` and hands it to the backend, so the backend can read all guest memory.
- The monitor's rate limiter does not apply, so the backend must limit the drive.
- The monitor cannot take its own snapshot of a guest with such a drive.

### FUSE-backed drive file

The server mirrored a host directory at a mount point inside the jail, and the monitor opened the file there:

```
passthrough_hp --foreground --nopassthrough -o allow_other /root/m258/run/fuse-src <jail>/fuse
{"drive_id":"workspace","path_on_host":"/fuse/workspace.img","is_root_device":false,"is_read_only":false,"cache_type":"Writeback"}
```

`--nopassthrough` makes the server serve every read and write itself. Without it the kernel may read the file directly, past the server (`passthrough_hp.cc:193-194`). The mount was made before the jailer started, and the monitor saw it inside its chroot.

A runner host needs no kernel module for this way either. `modinfo fuse` prints `filename: (builtin)`. It needs one mount per jail, made as root with `allow_other`.

## Results

fio 3.39 ran inside the guest for every throughput and latency number, with direct I/O. The host's cost came from `/proc/stat` and from each process's `/proc/PID/task/*/schedstat`, read before and after each job.

### First read

Stage one wrote a 1 GiB file of random bytes. Then the guest and the server stopped, and `dd if=workspace.img iflag=nocache count=0` dropped the file from the host's page cache.

`fincore` then reported 0 pages on the three ways, and the control's run lacked the tool. A fresh server and a fresh guest then read blocks that no server had served.

The job was `fio --rw=randread --bs=4k --direct=1 --ioengine=psync --number_ios=2000`. It ran on `/dev/vdb` at an offset of 7168 MiB for the never-written region, and on the 1 GiB file for stored data. Each cell is mean / median / 99th percentile in microseconds.

| 4 KiB read | Plain file | ublk | vhost-user-blk | FUSE file |
|---|---|---|---|---|
| First read, region never written | 101 / 84 / 200 | 97 / 88 / 151 | 105 / 94 / 175 | 110 / 103 / 220 |
| First read, data on the host's drives | 214 / 181 / 522 | 254 / 235 / 528 | 462 / 424 / 725 | 269 / 235 / 578 |
| Second read of the same blocks | 100 / 90 / 200 | 106 / 103 / 206 | 432 / 428 / 545 | 121 / 93 / 264 |

A first read through ublk cost 40 microseconds more than the control at the mean, and 53 at the median. The vhost-user-blk backend read the drives on every read, first or not, because nothing caches in front of it.

### Throughput

The file under test was 1 GiB. Pass 1 ran on a fresh sparse file, and pass 2 ran later on the same file. Cells are pass 1 / pass 2.

| Job in the guest | Plain file | ublk | vhost-user-blk | FUSE file |
|---|---|---|---|---|
| Sequential write, 1 MiB blocks, depth 8, MiB/s | 293 / 318 | 169 / 289 | 373 / 415 | 303 / 182 |
| Sequential read, 1 MiB blocks, depth 8, MiB/s | 1,223 / 370 | 458 / 338 | 530 / 444 | 2,138 / 885 |
| First sequential read after the restart, MiB/s | 400 | 379 | 465 | 348 |
| Random write, 4 KiB, depth 32, operations per second | 68,278 / 77,121 | 72,048 / 81,573 | 67,929 / 73,026 | 37,479 / 43,180 |
| Random write, 4 KiB, depth 1, operations per second | 12,157 / 12,108 | 13,501 / 11,209 | 7,325 / 7,320 | 12,999 / 11,387 |
| Random write, 4 KiB, `fsync` after each, operations per second | 4,349 / 4,097 | 3,489 / 3,459 | 3,353 / 3,340 | 963 / 722 |
| Random read, 4 KiB, depth 32, operations per second | 119,807 / 121,218 | 65,101 / 132,445 | 54,002 / 56,202 | 108,970 / 120,213 |
| Random read, 4 KiB, depth 1, operations per second | 15,824 / 15,604 | 15,657 / 15,806 | 2,230 / 2,260 | 14,820 / 15,541 |

The jobs were these, each with `--filename=/workspace/fio.dat --size=1G --direct=1`:

- Sequential: `--rw=write --bs=1M --ioengine=libaio --iodepth=8 --end_fsync=1`, and `--rw=read` with the same sizes.
- Random at depth 32: `--rw=randwrite` or `--rw=randread`, `--bs=4k --ioengine=libaio --iodepth=32 --runtime=20 --time_based`.
- Random at depth 1: `--bs=4k --ioengine=psync --runtime=15 --time_based`, with `--fsync=1` for the fsync row.

The control's two sequential read passes differ by a factor of 3.3. A gap smaller than that between two ways proves nothing.

Two readings hold across both passes. The FUSE file was slowest where each write is flushed, and vhost-user-blk was slowest on single small reads.

On the plain file, ublk and the FUSE file, the monitor reads through the host's page cache. On ublk and the FUSE file, warm reads never reached the server. Its processor time was 0.00 s in every such job.

The unmodified libublk example ran one pass on the existing file. It wrote sequentially at 334 MiB/s and ran 4,529 flushed writes each second.

### FIFREEZE

`fsfreeze -f /workspace` was timed in the guest with `date +%s%N` before and after, then undone with `fsfreeze -u`. The first freeze followed a 64 MiB write and a `sync`. The dirty runs copied 256 MiB from memory to the drive and froze at once.

| FIFREEZE | Plain file | ublk | vhost-user-blk | FUSE file |
|---|---|---|---|---|
| First freeze after the write, ms | 57.2 | 58.3 | 51.0 | 37.6 |
| Next nine freezes, nothing new, median ms | 5.5 | 2.8 | 6.1 | 2.7 |
| Dirty in the guest before each of three freezes, MiB (`Dirty:` in `/proc/meminfo`) | 160, 160, 160 | 160, 160, 152 | 160, 152, 152 | 160, 160, 128 |
| Those three freezes, ms | 770, 785, 736 | 711, 787, 754 | 458, 484, 466 | 844, 796, 764 |

A freeze with nothing to flush costs a few milliseconds on every way. A freeze with dirty pages costs the time to write them, about 210 MiB each second on ublk.

The freeze left a whole generation in the server's file on every way. With the guest frozen, `e2fsck -fn workspace.img` on the host returned 0. `debugfs -R 'cat /probe.bin' workspace.img | sha256sum` equalled the guest's `sha256sum /workspace/probe.bin`.

On ublk that also proves the guest's flush emptied the host's cache of the device.

### Host processor time per GiB

Each cell is processor seconds on the whole host for each GiB the job moved. The server's own share follows in brackets. The host figure counts the guest's virtual processors and the host's idle services, so it is an upper bound.

| Job | Plain file | ublk | vhost-user-blk | FUSE file |
|---|---|---|---|---|
| First sequential read after the restart | 1.82 | 2.31 (0.55) | 1.70 (0.48) | 2.40 (1.17) |
| Sequential write, pass 1 | 2.41 | 7.49 (0.51) | 8.80 (3.59) | 6.21 (3.92) |
| Sequential write, pass 2 | 2.14 | 3.13 (0.78) | 4.75 (2.86) | 8.99 (1.47) |
| Random write, depth 32, pass 1 | 6.68 | 7.33 (0.45) | 14.45 (2.82) | 18.55 (8.49) |
| Random write, depth 32, pass 2 | 6.27 | 6.48 (0.26) | 13.96 (3.11) | 17.04 (8.31) |
| Random write with `fsync`, pass 1 | 125.37 | 172.66 (14.09) | 194.10 (34.05) | 346.43 (89.00) |

The ublk server used the least processor time of the three servers in every write job. In the four rows without `fsync`, its process used 0.26 to 0.78 s for each GiB.

### Write amplification

Four workloads ran between pins on each way. A pin was `sync; fsfreeze -f /workspace` in the guest. At each pin a helper hashed the backing file in 64 KiB blocks, and two pins were compared.

A chunk counts as dirty when any byte in it changed. A server's dirty bitmap marks every write, so it can count the same or more.

Each cell is dirty chunks, their total size, and that size over the bytes the workload wrote. A range shows the spread across the four ways.

| Workload | Bytes written | 64 KiB chunks | 256 KiB chunks | 1 MiB chunks | 4 MiB chunks | 8 MiB chunks |
|---|---|---|---|---|---|---|
| One new 1 MiB file | 1,048,576 | 23 to 24, 1.5 MiB, 1.5× | 9, 2.2 MiB, 2.2× | 6, 6 MiB, 6× | 6, 24 MiB, 24× | 5, 40 MiB, 40× |
| 1,000 new 4 KiB files in 20 directories | 4,096,000 | 81 to 83, 5.2 MiB, 1.3× | 25 to 26, 6.5 MiB, 1.7× | 11 to 12, 12 MiB, 3.1× | 8 to 9, 36 MiB, 9.2× | 7, 56 MiB, 14.3× |
| 100 random 4 KiB overwrites in a 1 GiB file | 409,600 | 104 to 105, 6.6 MiB, 16.8× | 103 to 104, 26 MiB, 66.6× | 100 to 101, 101 MiB, 259× | 86, 344 MiB, 881× | 72, 576 MiB, 1,475× |
| One 4 KiB append | 4,096 | 6 to 7, 0.4 MiB, 112× | 5, 1.25 MiB, 320× | 5, 5 MiB, 1,280× | 5, 20 MiB, 5,120× | 4, 32 MiB, 8,192× |

The size and ratio in each cell are the largest of the four ways. The way does not move the result by more than one chunk, because ext4 and the chunk size decide it.

The smallest change dirties four to seven chunks at every size, where its data fills one block. The spike did not trace the other blocks. The journal and the file system's own tables are the likely rest.

So each pin with any write costs about five chunks. Today's 8 MiB chunk makes that 32 to 40 MiB, and a 1 MiB chunk makes it 5 to 6 MiB.

Of the three sizes D18 asks for, 1 MiB, 4 MiB and 8 MiB, 1 MiB is cheapest on every workload. The two smaller sizes are cheaper still.

A smaller chunk means more objects and more rows for each generation, which this spike did not measure. Dimension 6.1 measures that side.

## Kill and restart

The guest wrote 64 MiB of random bytes to `/workspace/probe.bin`, ran `sync`, and ran FIFREEZE. Each kill was `kill -9` on the server's process identifier. The read-back was `echo 3 > /proc/sys/vm/drop_caches; sha256sum /workspace/probe.bin` in the guest.

The mid-write writer was `dd if=/dev/urandom of=/workspace/mid.bin bs=64k count=30000 oflag=direct,dsync`. It flushes after every block, so the server holds a request at almost any instant. The kill came 2 s after the writer started, and the restart about 12 s after the kill.

| | ublk, `UBLK_F_USER_RECOVERY` | ublk, with `UBLK_F_USER_RECOVERY_REISSUE` | ublk, no recovery flag | vhost-user-blk | FUSE file |
|---|---|---|---|---|---|
| Server | rublk `-r`, as shipped | rublk with one changed line | libublk's example, as shipped | `qemu-storage-daemon` | `passthrough_hp` |
| Device after the kill | stays, state `QUIESCED` | stays, state `QUIESCED` | node removed, state `DEAD` | socket file stays, link dead | mount stays, dead |
| Idle guest after the kill | answers until it reads the drive, then stops answering at all | not run | reads fail: `I/O error, dev vdb … (READ)` | answers; a read of the drive hangs | reads fail at once: `I/O error, dev vdb`, `EXT4-fs error` |
| Re-attach | `rublk recover -n 0`: 109, 110 and 115 ms | 112 ms | none | backend up again on the same socket in 108 and 112 ms; the monitor never reconnects | server mounted again in 21 and 22 ms; the monitor's open file stays dead |
| Synced file after the restart | matches, same guest | matches, same guest | matches after a fresh boot | matches after a fresh boot; the monitor needed `SIGKILL` | matches after a fresh boot |
| Guest when the kill lands mid-write | freezes; then `I/O error, dev vdb, sector 8777088 op 0x1:(WRITE)`, `Aborting journal`, `Remounting filesystem read-only`; `dd` exits 1 | freezes for the outage; then `dd` writes all 30,000 blocks and exits 0; no new line in `dmesg` | not run | the writer hangs for good, at the same size 4 minutes later; the guest still answers | `dd: Input/output error` after 2.2 s; `JBD2: I/O error`, journal aborted, read-only |
| `e2fsck -fn` return code on the file afterwards | 4, then `recovery complete` at the next mount | 0 | 0 | 0, then `recovery complete` | 0, then `recovery complete` |

No guest panicked in any run. The monitor's process stayed alive after every kill.

### ublk re-attaches in place

The device stayed at `/dev/ublkb0` in state `QUIESCED`, and `rublk recover -n 0` brought a new server to state `LIVE`. The guest then read the synced file with no error in `dmesg` and no reboot.

### The reissue flag decides what a mid-write kill costs

With `UBLK_F_USER_RECOVERY` alone, the write the dead server held failed in the guest, and ext4 went read-only. With `UBLK_F_USER_RECOVERY_REISSUE` the driver sent that write to the new server, and the guest saw a pause.

The shipped rublk has no option for the second flag. The spike changed `src/args.rs:173` to set both flags and `src/main.rs:282` to keep them at recovery.

### The whole guest freezes while the device is quiesced

The guest stopped answering on its network, not only on its drive. The monitor's device thread sat in state `D`, and its `/proc/PID/task/TID/stack` read `blkdev_read_iter`, `filemap_read`, `folio_wait_bit_common`. The guest answered again one second after the recovery.

### A first mid-write run that proved less

The first writer flushed only at its end, `dd bs=1M count=1500 oflag=direct conv=fsync`. It finished with exit 0 under `UBLK_F_USER_RECOVERY` alone. The likely reason is that the host's cache held its writes, so the dead server held no request.

### The other two ways did not re-attach, with or without the API

A second boot gave the monitor an API socket, and the kill and restart ran again. `PATCH /drives/workspace` answered `HTTP 400` on both ways:

- vhost-user-blk: `Vhost error: vhost-user: socket is broken: Broken pipe (os error 32)`.
- FUSE file: `Error manipulating the backing file: Socket not connected (os error 107) /fuse/workspace.img`. The jail still held the dead mount at that path.

### A dead ublk device keeps its number

After the kill with no recovery flag, the next `add -n 0` failed with `UringIOError(-17)`, which is "file exists". The server must delete a dead device before it reuses the number.

### A recovered server against a fresh one

One pair of single runs compared a recovered server with a fresh one, with the sequential write job. The fresh server wrote 324 MiB/s and the recovered one 216 MiB/s. The passes above spread as widely, so one pair cannot show a slowdown.

## Rewind

The guest wrote generation 1: `gen.txt` holding `generation-1`, and a 16 MiB file `a.bin`. Under `fsfreeze -f`, the host copied the backing file with `cp --sparse=always`. The guest then wrote generation 2: it changed `gen.txt`, removed `a.bin`, added `b.bin`, ran `sync` and read both files.

The guest unmounted `/workspace`. The host copied generation 1 back over the same file with `cp --sparse=always gen1.img workspace.img`. The inode number stayed 10631183, so each server kept its open file.

The guest mounted again and read `gen.txt`, `a.bin` and the directory.

| Rewind | Plain file | ublk | vhost-user-blk | FUSE file |
|---|---|---|---|---|
| Unmount, rewind, mount; nothing dropped anywhere | generation 1 | **generation 2, stale** | generation 1 | **generation 2, stale** |
| The same, after the host drops its cache of the drive | not needed | generation 1 | not needed | generation 1 |
| A guest process holds `/dev/vdb` open across it; host cache dropped where the way has one | generation 1 | generation 1 | generation 1 | generation 1 |

### The guest's block cache needs no drop

On the plain file and on vhost-user-blk, no second host cache sits over the file. On both, the remounted guest read generation 1 with nothing dropped. It did so even while `sleep 300 < /dev/vdb` held the device open in the guest.

### The host's cache of the ublk device needs a drop

The monitor reads `/dev/ublkb0` through the host's block cache, and the guest's unmount does not empty that cache. After `blockdev --flushbufs /dev/ublkb0` on the host, the guest read generation 1. `a.bin` matched its SHA-256.

The FUSE file went stale for a like reason. `passthrough_hp` lets the kernel keep the file's pages for a day (`passthrough_hp.cc:883`, `:1501`). `dd of=<jail>/fuse/workspace.img oflag=nocache conv=notrunc count=0` dropped them, and the guest then read generation 1.

## Module facts

| Question | Answer | Source |
|---|---|---|
| Is `ublk_drv` built for the host kernel? | Yes, as a module: `CONFIG_BLK_DEV_UBLK=m` | `grep CONFIG_BLK_DEV_UBLK /boot/config-6.12.111+deb13-amd64` |
| Was it loaded? | No: the count was 0 before the spike | `lsmod \| grep -c '^ublk_drv'` |
| `modinfo ublk_drv` | `filename: /lib/modules/6.12.111+deb13-amd64/kernel/drivers/block/ublk_drv.ko.xz`, `description: Userspace block device`, `author: Ming Lei <ming.lei@redhat.com>`, `intree: Y`, `depends:` empty, `signer: Build time autogenerated kernel key`, `parm: ublks_max:max number of unprivileged ublk devices allowed to add(default: 64)` | `modinfo ublk_drv` |
| What loading it adds | `/dev/ublk-control`, `crw------- 1 root root 10, 260` | `ls -l /dev/ublk-control` |
| Driver features | `0x1fe`: `COMP_IN_TASK`, `NEED_GET_DATA`, `USER_RECOVERY`, `USER_RECOVERY_REISSUE`, `UNPRIVILEGED_DEV`, `CMD_IOCTL_ENCODE`, `USER_COPY`, `ZONED` | `rublk features` |
| `modinfo dm_clone` | `modinfo: ERROR: Module dm_clone not found.` The kernel has `# CONFIG_DM_CLONE is not set` | `modinfo dm_clone`; `/boot/config-6.12.111+deb13-amd64` |
| `fuse` | built in: `CONFIG_FUSE_FS=y`, `filename: (builtin)` | `modinfo fuse` |
| `io_uring` | on: `kernel.io_uring_disabled` is 0 | `cat /proc/sys/kernel/io_uring_disabled` |

This kernel's driver lacks the features rublk lists after `ZONED`: `USER_RECOVERY_FAIL_IO`, `UPDATE_SIZE`, `AUTO_BUF_REG`, `QUIESCE`, `PER_IO_DAEMON`, `BUF_REG_OFF_DAEMON` and `BATCH_IO`. It also lacks `ZERO_COPY`. So a quiesced device on this host can only hold its requests, never fail them.

## What the build must carry

1. **Both recovery flags.** `afr_volume` creates its device with `UBLK_F_USER_RECOVERY` and `UBLK_F_USER_RECOVERY_REISSUE`. A write sent twice lands on the same bytes of the local file, so a reissue is safe.
2. **A host cache drop at every rewind.** The runner runs the `BLKFLSBUF` ioctl on `/dev/ublkbN` after the guest unmounts. Without it the guest mounts the newer generation.
3. **A real flush.** The server answers a flush with `fsync`, as rublk does (`src/loop.rs:113`). The libublk example calls `sync_file_range` with no flags (`examples/loop.rs:135`), which its manual page calls a no-op; no test here checked that.
4. **A short outage.** A quiesced device freezes the whole guest, so the guest agent cannot answer. The runner recovers the device or ends the run, as Dimension 5.4 says.
5. **Host setup.** A runner host loads `ublk_drv` at boot, and libublk makes `/run/ublksrvd` world-writable. Each sandbox takes a host-wide device number, and a dead device is deleted before reuse.

Every way showed `discard_max_bytes 0` on `vdb` in the guest (`/sys/block/vdb/queue/discard_max_bytes`). So blocks the guest frees stay allocated in the sparse file. Firecracker 1.18's drive page refers to a discard setting, `block-discard.md`, which this spike did not turn on.

## Checked on the build, Nov 28, 2026

These three were read on `zombie-dev-worker-ant` from the kernel lane's own microVM, with `afr_volume` serving the workspace drive through ublk at 8 MiB chunks. Everything lived under `/root/m258` again.

### Discard is not offered to the guest

A lane guest on Firecracker 1.18.0 printed these for its workspace drive:

```
discard_max_bytes=0
discard_granularity=0
discard_max_hw_bytes=0
write_zeroes_max_bytes=0
logical_block_size=512
physical_block_size=4096
```

So the guest issues no discard and no `fstrim` reaches the volume. `afr_volume` therefore builds none: `Request::Discard` is in the disk seam and the volume refuses it.

Firecracker 1.18.0 can offer it. Its `BlockDeviceConfig` carries a `discard` field.

The binary holds the refusals "Discard is not supported with the async IO engine." and "Discard is not supported with read-only drives." (`strings firecracker`). Turning it on needs four changes:

1. The workspace drive's machine configuration sets `discard`, on the synchronous engine the drive already uses.
2. The ublk device advertises discard and write-zeroes limits. libublk 0.4.8's `set_default_params` sets `UBLK_PARAM_TYPE_BASIC` alone (`src/io.rs:1071-1089`). The queue would add `UBLK_PARAM_TYPE_DISCARD` and answer `UBLK_IO_OP_DISCARD` and `UBLK_IO_OP_WRITE_ZEROES`.
3. The volume frees a discarded chunk in its cache and marks it written, so the next delta names it as zeros. A delta cannot leave a chunk out: the restore would read the parent's bytes there.
4. The guest mounts the workspace with `discard`, or runs `fstrim` before a save.

### A restored guest reads before its last chunk arrives, at 8 MiB

`test_a_restored_guest_reads_before_every_chunk_is_fetched` passed on the lane: `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 81 filtered out; finished in 14.61s`.

### The monitor task the host logged as blocked

The dev host logged a `firecracker` task blocked for over 362 seconds during §5's work. The cause is recorded where it was fixed, in `afr_volume/src/layer/ublk/device/queue.rs`.

A queue that ended for any reason but the driver taking it down was dropped with commands still in flight. Dropping the queue unregisters its ring's files, and this kernel waits for a ring's commands before it lets the files go. So the drop never returned and the server never came back.

The monitor's `fsync` then waited on writeback that no server answered, and that wait takes no signal.

The queue now closes its ring first. The driver takes the commands back and holds the device for the next server, and the queue's drop returns.

### A stalled origin, with and without the fix

Dimension 5.9's trial restores a guest lazily and makes the origin hold a read and never answer. It has the guest read, then kills and destroys the sandbox. It holds each step to `kernel.hung_task_timeout_secs`, the kernel's own bound.

With the fix it passed: `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 83 filtered out; finished in 4.71s`. A kill and a destroy now tell the volume it is detached first. So the read the origin holds fails at once and the monitor waits on nothing when the signal lands.

Run once without those two calls, on the host's clone only, the trial never ended and was stopped after 600 seconds. It left a device no command can remove:

| Task | State | Where it waits, from `/proc/PID/task/TID/stack` |
|---|---|---|
| the monitor's `fc_vcpu 0`, exiting | `D` | `bdev_release`, `blkdev_flush_mapping`, `truncate_inode_pages_range`, `folio_wait_bit_common`: it holds the disk's open lock and waits on a page under the read no server answers |
| the lane's last thread, exiting | `D` | `blkdev_open`, `bdev_open`: it waits for that lock, and it still holds the queue's ring and the driver's device open |
| a helper sent to delete the device | `D` | `ublk_ctrl_del_dev`, `ublk_stop_dev`, `ublk_wait_tagset_rqs_idle`: it waits for the read to end |

`/sys/kernel/debug/block/ublkb0/hctx0/busy` showed one `READ` with `state=in_flight`. The driver fails a dead server's requests only when the server's ring closes.

The ring stays open while one thread of its process lives, that thread waits on the monitor, and the monitor waits on the read. A thread that only exits cancels nothing on the ring, so the three wait on each other for good.

The fix removes the first step: the read fails before the monitor is signalled.

### The same wait, reached without a kill

That fix covers a monitor the engine ends. A monitor ended from outside, by the kernel for memory or by an operator, exits on the held read all the same.

A sandbox then dropped with no kill and no destroy opened the drive to write it back. That is the second row of the table above, with the runner alive.

Three changes close it, all in code that was there. A drive dropped without `Served::remove` tells its disk it is detached before it stops (`afr_volume/src/layer/ublk/device/mod.rs`, `Drop for Device`). So the held read fails, the monitor's close returns, and the drop opens no drive.

A save's write-back refuses a disk that ended before it opens the drive (`settle`, the same file). A park that failed ends its disk before it releases the monitor, as a kill does (`afr_engine_firecracker/src/engine/vm.rs`, `park`).

Dimension 5.9's trial now runs both orders. The second restores a guest lazily and has the origin hold the guest's read. It sends the monitor `SIGKILL` by its process identifier and waits until a task of the monitor shows state `D`.

Then it drops the sandbox on a thread of the lane. On `zombie-dev-worker-ant`, kernel `6.12.118+deb13-amd64`, on Nov 28, 2026: `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 83 filtered out; finished in 9.16s`. After it `lsmod` showed `ublk_drv` with a use count of 0, `/dev` held `ublk-control` alone, and `ps -eo state` listed no task in state `D`.

The trial's origin now lets its held read go when the trial ends, passed or failed, so a failing run leaves no request unanswered. The order was not run with the fix removed: that run is the one that cost a reboot.

The full kernel lane then ran once on the same build: `test result: FAILED. 83 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 369.21s`. The one failure is again `test_toolbox_build_is_reproducible`, whose second build printed `curl: (6) Could not resolve host: github.com` from the lane's own network namespace. After it `ublk_drv` had a use count of 0 and no task was in state `D`.

`rmmod ublk_drv` and `rm -rf --one-file-system /root/m258` both returned 0, and `lsmod | sort`, `/proc/mounts`, `ip -br link`, `ls /dev` and `ls /run` matched their state before the run. The runner service stayed `active` with `MainPID=869` and `NRestarts=0`. `df -k /` showed 8,192 KiB more used than before, outside `/root/m258` and not traced.

**Still open: a runner killed while one of its threads waits on a drive.**

The driver fails a dead server's requests when the queue's ring closes. On a `SIGKILL` the ring closes only when the runner's last thread has exited.

A thread inside `fsync`, `BLKFLSBUF`, an `open` or `UBLK_CMD_STOP_DEV` on its own drive waits where no signal reaches it. It waits on requests only that ring's close can fail, so it never exits.

This was read from the driver's source (`ublk_uring_cmd_cancel_fn`, `ublk_wait_tagset_rqs_idle`) and the stacks above, and not run, because the run would hold the host. It is reachable when a runner is killed during a save's write-back.

Nothing inside the runner's process can close it. The wait has to happen in another process, or the block server has to, and either is new code for Indy to choose.

**The dev host held that device until it was rebooted on Nov 28, 2026.**

After that run `/dev/ublkb0`, `/dev/ublkc0` and `/dev/ublk-control` were present, and `ublk_drv` was loaded with a use count of 4. `loop` showed a use count of 4 against 2 before, and the three tasks above could not be killed. The reboot cleared them.

Before the next trial `lsmod` listed no `ublk_drv`, `/dev` held no `ublk` node, and no task was in state `D`. The runner service was `active` with `MainPID=869` and `NRestarts=0`.

### An origin that fails mid-fill

Dimension 5.10's trial fails every read of the origin once the guest has booted on a lazily restored volume. The guest's read of the file fails, the sandbox reads ended, and a later save is refused and opens no publication: `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 83 filtered out; finished in 4.53s`.

### The host after this run

`modprobe ublk_drv` ran at 07:08 AM and `rmmod ublk_drv` at 07:50 AM, UTC by the host's clock, with return code 0. `rm -rf --one-file-system /root/m258` removed the builder tree, the clone and the lane's state. The lane ran inside bubblewrap with a network namespace and a `/run` of its own, so nothing was made outside that directory.

| Check | Before | After | Source |
|---|---|---|---|
| Used on `/`, KiB | 9,161,108 | 9,161,108 | `df -k /` |
| Runner service | `active`, `MainPID=505404`, `NRestarts=0`, active since Nov 26, 2026 | the same | `systemctl show agentsfleet-runner -p MainPID -p NRestarts -p ActiveState -p ActiveEnterTimestamp` |
| Loaded modules, mounts, network links, `/dev`, `/run` | recorded | no difference | `diff` on `lsmod \| sort`, `/proc/mounts`, `ip -br link`, `ls /dev` and `ls /run` |

The full kernel lane ran once on this host: `test result: FAILED. 81 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 369.32s`. The one failure is `test_toolbox_build_is_reproducible`, whose second build could not resolve `github.com` from the lane's own network namespace. Every Firecracker, snapshot, volume and supervisor trial passed.

## Not measured

- A read that fetches from Cloudflare R2. Every server here served a local file.
- The monitor's rate limiter, which was off on every way.
- More than one guest at a time, and the memory the host's cache of a ublk device costs.
- arm64, and a loss of power on the host.
- Repeats. Each number is one run, or two where a table shows two passes.

## Cleanup

`modprobe ublk_drv` ran at 06:17 PM and `rmmod ublk_drv` at 07:17 PM, with return code 0. `fuse` is built in, so nothing was loaded for it. The network namespace was unmounted, which removed its tap.

libublk had made `/run/ublksrvd` outside `/root/m258`. It was empty at the end, and `rmdir` removed it. `rm -rf --one-file-system /root/m258` then removed everything else.

| Check | Before | After | Source |
|---|---|---|---|
| Used on `/`, KiB | 9,230,820 | 9,136,480 | `df -k /` |
| Runner service | `active`, `MainPID=505404`, `NRestarts=0`, active since Nov 26, 2026 | the same | `systemctl is-active agentsfleet-runner`; `systemctl show … -p MainPID -p NRestarts -p ActiveEnterTimestamp` |
| Loaded modules | 143 lines | the same names | `lsmod \| sort`, compared with `diff` |
| Mounts, network links, `/dev` | recorded | no difference | `diff` on `/proc/mounts`, `ip -br link` and `ls /dev` |

The spike's helper scripts lived in `/root/m258/bin` and went with it. Copies sit outside the repository until the stream ends. `/root/m258-spike`, from the Nov 26, 2026 spike, was left as it was found.
