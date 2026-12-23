---
type: explanation
audience: contributor
verified: 2026-12-23
executable: false
---

# File delivery concurrency

## Background delivery

A runner test stalls the file endpoint and finishes another chat on the same fleet. After restart the worker sends only the remaining bytes.

The runner still has to seal local snapshots before releasing the guest. The wait for remote storage happens separately.

## Native R2 multipart upload

Each generated file now occupies one object. The daemon uses the existing checkpoint storage client. It writes files up to 8 MiB in one PUT and uploads larger files in native parts. A full download uses one GET.

The table compares commit `0d4b15ec44` with the first multipart implementation at `67929b694c`. Each cell shows the earlier value followed by the new one. Times are medians of six samples per file size and implementation.

| File | Objects | Publish (ms) | Download (ms) |
|---|---:|---:|---:|
| 291 KiB | 1 → 1 | 93.5 → 125 | 42 → 76.5 |
| 5 MiB | 5 → 1 | 940 → 329 | 375 → 103 |
| 20 MiB | 20 → 1 | 4,281 → 1,671 | 878 → 542 |

For 20 MiB, median publication time fell 61% and download time fell 38%. The earlier implementation wrote 20 objects, performed 39 verification GETs and needed 20 GETs to download. The new path initiates one upload, sends three parts, completes the upload and performs one verification GET. These counts exclude bucket probes, retries and cleanup.

For 291 KiB, median publication took 31.5 ms longer and download took 34.5 ms longer. Both versions used one object. Publication ranged from 82 to 136 ms before and 29 to 338 ms after. Both versions wrote one object and immediately read the full object back. The six mixed-size samples alone cannot distinguish a regression from host variation.

### Method

The Rust integration fixture used the actual runner and tenant routes, PostgreSQL 19, NATS, the storage SDK and a loopback S3 test server. Both binaries used the unoptimized test profile. With compilation stopped, the runs alternated in the order new, old, old, new. Each process used three rounds of 291 KiB, 20 MiB and 5 MiB, with a fresh file slot for each upload. The fixture runs the five bucket capability requests before starting the timer for the first file.

Publication starts at the first append and ends after the daemon verifies the object and commits availability. Download includes reading the full response. The fixture checked every response byte and counted objects remaining in the test bucket. These times exclude guest capture, chat settlement, browser rendering and live Cloudflare latency.

## Single PUT follow-up

A trace of the 291 KiB case at `67929b694c` showed one PUT and a full verification GET before publication. The earlier block implementation did the same for this size. The initial timing difference cannot be attributed to a multipart request.

The daemon now uses the checkpoint signer to bind the create-only condition, length and SHA-256. A matching checksum in a successful PUT response saves one round trip and 291 KiB of readback for this file. The [route test](../../rustd/crates/daemon/afd_api/tests/integration_fleet_routes/artifacts.rs) counts reads and exercises missing and conflicting checksums, existing objects and corrupt retries.

| 291 KiB | Before | Checksum confirmed |
|---|---:|---:|
| Storage requests to publish | 2 | 1 |
| Median publish | 41.5 ms | 34.0 ms |
| 95th percentile publish | 147.8 ms | 159.8 ms |
| Median download | 20.0 ms | 21.0 ms |

The median publish time fell 18%. The slowest 5% did not improve. Download still takes one GET. The reliable saving is one storage read when the bucket confirms the checksum. An existing object or an omitted checksum still requires readback.

Each build served 264 fresh files in eight processes of 33 slots. The order was before, after, after, before, repeated four times. The first slot of every process is included. Every response body matched the input. Both builds used the same handlers and timing boundaries as above, with compilation stopped. The updated loopback HTTPS server computes SHA-256 on the request body and closes each connection. The shared host was variable. These times do not predict live R2 latency.

## Earlier schedule measurements

The following loopback rerun used the same harness and delay rules described below with one block per file. Three repetitions per case produced these median batch times in seconds.

The adaptive column uses the runner window with its default starting width of two. Compilers and browser tests shared this host, so small differences and the high variance in the healthy cases warrant a repeat on production-like hardware.

| Batch | Response | 1 | 2 | 4 | 8 | Adaptive |
|---|---|---:|---:|---:|---:|---:|
| 100 × 64 KiB | Healthy | 0.223 | 0.243 | 0.510 | 0.598 | 0.402 |
| 100 × 64 KiB | Delayed | 5.697 | 2.766 | 1.807 | 1.729 | 2.923 |
| 24 × 1 MiB | Healthy | 0.486 | 0.403 | 2.443 | 1.239 | 0.966 |
| 24 × 1 MiB | Delayed | 2.972 | 2.496 | 1.428 | 1.651 | 1.426 |

No single width won all four cases. The worker retains the configurable starting width, then adjusts by observed throughput and congestion.

In-flight memory scales with block size and active jobs. These measurements exclude remote storage and multi-block verification.

## Historical baseline

On this host, four concurrent requests gave the best median for 100 one-mebibyte files with no injected delay. Eight won the same comparison when the server delayed requests and failed one first attempt in ten. At 16, small files on the delayed connection finished sooner, but larger files could take longer and used more concurrent buffers.

## Original whole-file comparison

A Python 3.11+ harness using aiohttp 3.14.4 ran a loopback client and server in one process in the Linux development environment. A Rust compilation shared the host for part of this run. The data covers the cost of scheduling, transferring, saving and checking file bytes locally. It excludes sandbox reads, the production runner, database latency, TLS and Cloudflare R2. Rerun against a representative deployment before tuning a fleet.

- Generate a random payload for each size and compute its SHA-256 once. Reuse those bytes for all requests of that size.
- Use a persistent HTTP client with a semaphore limiting simultaneous file jobs. Start every job together. Each job posts the payload once and holds its slot through retries.
- In the delayed cases, sleep 20 milliseconds per request and return HTTP 503 for the first attempt of each zero-based index divisible by ten. Retry after 250 milliseconds. In a one-file delayed batch the single request retries.
- For each successful request, write to a unique temporary path, read it back, check the SHA-256, remove the file and return HTTP 204. Filesystem caching is enabled.
- Repeat each case three times. Record median batch wall time in seconds. Each column is a fixed concurrency, so a ten-file batch can use at most ten of the 16 slots.

## Measurements

| File size | Files | Response | 1 | 2 | 4 | 8 | 16 |
|---|---:|---|---:|---:|---:|---:|---:|
| 64 KiB | 1 | Healthy | 0.0018 | 0.0015 | 0.0011 | 0.0008 | 0.0011 |
| 64 KiB | 10 | Healthy | 0.0193 | 0.0103 | 0.0170 | 0.0165 | 0.0207 |
| 64 KiB | 100 | Healthy | 0.2308 | 0.1629 | 0.1602 | 0.1274 | 0.1086 |
| 64 KiB | 1000 | Healthy | 1.5721 | 1.6126 | 1.7301 | 1.9943 | 2.0724 |
| 64 KiB | 1 | Delayed | 0.2969 | 0.2958 | 0.2959 | 0.2978 | 0.2955 |
| 64 KiB | 10 | Delayed | 0.4928 | 0.2975 | 0.3000 | 0.3037 | 0.3025 |
| 64 KiB | 100 | Delayed | 5.1324 | 2.5995 | 1.5651 | 0.9512 | 0.7380 |
| 64 KiB | 1000 | Delayed | 52.7575 | 29.5030 | 16.0513 | 8.5174 | 5.7594 |
| 1 MiB | 100 | Healthy | 2.2408 | 1.8219 | 1.2070 | 1.3464 | 1.4382 |
| 1 MiB | 100 | Delayed | 6.6390 | 3.4971 | 2.6152 | 1.9525 | 2.1664 |
| 8 MiB | 10 | Healthy | 1.6257 | 1.7463 | 1.7045 | 1.4589 | 1.4369 |
| 8 MiB | 10 | Delayed | 1.9001 | 1.1960 | 0.9866 | 1.8367 | 1.1826 |

## Adaptive policy

A second run called the [Rust scheduler](../../rustd/crates/runner/afr_supervisor/src/run_loop/delivery/window.rs) from the same loopback harness. The harness loaded the Rust module as a shared library, reset its window to two at each trial and admitted jobs whenever a request finished. It reported bytes and repeated failures for each completed file. For these known-size fixtures it also limited active jobs to the 16 MiB raw file budget divided by file size. These timings include HTTP and local disk. They exclude guest reads, JSON encoding and the rest of the runner.

The first version halved the window for every recovered retry. For 1,000 delayed 64 KiB files, that gave a 27.039 second median. Charging an isolated retry to elapsed time instead took 15.473 seconds in a separate trial. The table below repeats the comparison against two fixed slots using the revised policy and the byte budget. Compilation shared the host throughout these trials. Compare columns within a run, as host load varied across runs.

| File size | Files | Response | Fixed at two (s) | Adaptive (s) | Peak width |
|---|---:|---|---:|---:|---:|
| 64 KiB | 1 | Healthy | 0.0072 | 0.0087 | 2 |
| 64 KiB | 10 | Healthy | 0.0637 | 0.0969 | 4 |
| 64 KiB | 100 | Healthy | 0.5812 | 0.437 | 6 |
| 64 KiB | 1000 | Healthy | 5.5698 | 5.6163 | 8 |
| 64 KiB | 1 | Delayed | 0.3011 | 0.3075 | 2 |
| 64 KiB | 10 | Delayed | 0.3049 | 0.3016 | 5 |
| 64 KiB | 100 | Delayed | 2.8731 | 2.0326 | 8 |
| 64 KiB | 1000 | Delayed | 29.0232 | 17.0667 | 8 |
| 1 MiB | 100 | Healthy | 1.771 | 1.5158 | 7 |
| 1 MiB | 100 | Delayed | 4.1434 | 2.6284 | 8 |
| 8 MiB | 10 | Healthy | 1.0776 | 2.3148 | 2 |
| 8 MiB | 10 | Delayed | 1.1693 | 1.3794 | 2 |

The initial width comes from the runner's file-operation setting. After a full window, the runner adds one job when completed bytes per second hold or improve and removes one when throughput drops. Repeated retries for the same file or a retryable failure after all attempts halve the width. A single recovered retry already affects throughput through its duration.

Available memory and the configured byte budget also bound admission. At the default setting the runner starts with two jobs and can grow to eight small files. A command with unknown output size reserves a full 8 MiB until its request completes, so at most two such files transfer together by default. The raw byte budget excludes encoding, request buffers and allocator overhead.

Small batches can finish sooner at a fixed width. The scheduler needs completions to measure throughput, and the 8 MiB cases allow two active files under either policy. The measurements describe batch completion. They do not measure time to a visible reply. This historical version waited for delivery before settling a turn. The current worker runs after settlement.
