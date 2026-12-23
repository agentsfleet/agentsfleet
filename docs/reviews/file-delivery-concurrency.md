---
type: explanation
audience: contributor
verified: 2026-12-23
executable: false
---

# File delivery concurrency

On this host, four concurrent requests gave the best median for 100 one-mebibyte files with no injected delay. Eight won the same comparison when the server delayed requests and failed one first attempt in ten. At 16, small files on the delayed connection finished sooner, but larger files could take longer and used more concurrent buffers.

## Method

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

## Runner policy

The initial width comes from the runner's file-operation setting. After a full window, the runner adds one job when completed bytes per second hold or improve and removes one when throughput drops. A retry halves the window. Available memory and the configured byte budget also bound admission. This keeps the default initial width at two with room to grow to eight for small files. The raw byte budget excludes encoding, request buffers and allocator overhead.

A benchmark of fixed widths cannot establish the best policy for every workload. The runner tests exercise growth, backoff and version checks separately.
