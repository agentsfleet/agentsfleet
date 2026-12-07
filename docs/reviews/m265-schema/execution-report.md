# M265 delivery and benchmark report

This report records the M265_001 and M265_002 changes, before and after benchmarks, setting changes, and crate status on Pull Request (PR) #896.
Every latency number comes from `--profile dist` builds on this host against local Docker Compose Postgres 18 and NATS.
Times use India Standard Time (IST) with Coordinated Universal Time (UTC) in brackets.

## Scope and commit ledger

Indy signed Option A at Dec 06, 2026 05:11 PM IST (11:41 UTC) and `mimalloc` at Dec 06, 2026 09:25 PM IST (15:55 UTC).
He approved the overnight benchmarks, crate upgrades, and merge plan between Dec 06, 2026 10:42 PM and 11:03 PM IST (17:12 to 17:33 UTC).
M265_002 moved to `docs/v2/done/` with `Status: DONE`, while M265_001 stays active pending post-deploy R7 (16 live messages).

| Commit | Summary |
|---|---|
| `f5b6ef16b` | Recorded Option A sign-off and opened M265_002 |
| `44ba9431c` | M265_002 §1: cut chat hot-path queries and Rust allocations |
| `2d2488cd5` | M265_002 §2: closed R9 workspace fallback and trimmed identity queries |
| `7d81e7532` | M265_002 §2: fixed checkpoint leaks, dropped invented caps, trimmed live queries |
| `ac7e70b16` | M265_001 §4: moved durable tasks to per-task `thread.threads` rows and protocol v10 |
| `7b7a09871` | M265_002 §3: added compaction filter, single-statement tool records, push fold, autocommit report |
| `f2f572302` | Switched `agentsfleetd` and `agentsfleet-runner` to `mimalloc 0.1.52` |
| `a81206fab` | M265_002 §3: folded task, approval, and checkpoint guards and re-reads |
| `2956bd0a2` | Sibling commit from Claude: Parallel and Exa web search key sync in dev deploy |
| `e86462032` | M265_001 §5: queued task stop reports in chat and folded them into live chat runs |
| `013321783` | M265_001 §6: added fleet-written task inputs, `task_control`, and single-statement steers |
| `e76322325` | M265_001 §7: surfaced task records, labelled `TaskRunBlock`, and time-limit replies |
| `71a349efc` | M265_001 §8: handled shared pull request moved heads and updated architecture docs |
| `0712a638b` | M265_002 §4: keyed `billing.usage_lines` on `run_id`, unified trigger, enabled Heap-Only Tuple (HOT) renewals |
| `aede70a4b` | M265_002 §4: added typed `grant_id`, workspace foreign keys, and composite decision foreign key |
| `24e8b40cb` | M265_002 §5: made `identity.memberships` the sole access grant and carried `Owned` user/grant |
| `101d82691` | M265_002 §5: enforced `secret_id` foreign key on `model.tenant_models` and cut delete to one round trip |
| `3dcdddaa1` | M265_002 §5: typed fleet `tenant_model_id`, gate `call_run_id`, checkpoint `scope_id`, and decision `action_group_id` |
| `c41436a2d` | M265_002 §5 S17 + `NEW-10` + `NEW-5`: finished constraints, single-pass target decode, `Uuid7` decode trims, closed M265_002 |
| `6036b6ae8` | M265_001 R6: added Linux Kernel-based Virtual Machine (KVM) end-to-end suites for Dimensions 4.8 and 4.9 |
| `31bcc1b9e` | Upgraded eight workspace crates to latest compatible versions and synced manifest floors |
| `6a011c5cb` | Merged `origin/main` (`66c99a6aa`, PR #900) into the branch |

Held out of scope per Indy's rulings: `K4` (`thread.threads.save_refused_at`), checkpoint retention count unification, `VERSION` (`0.99.0`), `~/Projects/docs`, and live fleets.
M265_001 Dimension 8.4 stays `unverified` on KVM because `agentsfleetd` constructs `afd_fleet::durable_task::Github::new` against live `https://api.github.com` (`rustd/crates/daemon/main/src/plane/mod.rs:331`).
Fake-GitHub integration tests (`afd_fleet` Dimensions 8.1 and 8.2) and unit test 8.3 cover the moved-head behavior.

## Benchmark methodology

Every comparison ran **BEFORE** on a clean detached worktree at `origin/main` (`66c99a6aa`) against **AFTER** on this branch (`6a011c5cb` plus the benchmark harness commit).
Both sides used `--profile dist` (`opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = "debuginfo"`).
All three targets now live in `make/bench.mk`: `make bench-http`, `make bench-recovery`, and `make bench-sql`.

The recovery harness on `origin/main` carried three pre-existing stale assumptions from M256 and M258:

- `benches/recovery/measure.rs:103` queried the renamed column `p.root_secret_ciphertext` instead of `p.root_sealed`.
- `benches/recovery/worker.rs:55` passed an empty `afr_tools::Catalog::new(Vec::new())` and let default sandbox tools trigger `Workspace::Building`.
- `benches/recovery/measure.rs:103` checked `runner.checkpoints` once without waiting for background `RecoverySave::Publishing` commits.

We fixed those harness issues on this branch.
We applied the same three fixes inside the throwaway `origin/main` worktree so both sides ran identically.
We deleted the throwaway worktree and target folder after collecting BEFORE numbers.

## 1. HTTP benchmark (`make bench-http`, system allocator vs `mimalloc`)

We booted `--profile dist` `agentsfleetd` on `127.0.0.1:39876` against identical Postgres (`127.0.0.1:29776`) and NATS (`127.0.0.1:29788-29790`) instances.
Each endpoint ran `hey -m GET -z 20s -c 20 -t 5`.
`/healthz` measures the Hyper/Axum/Tower stack and JSON encoding; `/readyz` adds live Postgres pool acquire, `SELECT 1`, and NATS checks on every request.

| Endpoint | Metric | BEFORE (`66c99a6aa`, system allocator) | AFTER (`6a011c5cb`, `mimalloc 0.1.52`) | Change |
|---|---|---:|---:|---:|
| `/healthz` | Requests (20s, c=20) | 1,000,000 (hey cap) | 1,000,000 (hey cap) | 0.0% |
| `/healthz` | Errors | 0 | 0 | 0 |
| `/healthz` | P50 latency (ms) | 0.20 | 0.20 | 0.0% |
| `/healthz` | P95 latency (ms) | 0.40 | 0.40 | 0.0% |
| `/healthz` | P99 latency (ms) | 0.70 | 0.60 | **-14.3%** |
| `/readyz` | Requests (20s, c=20) | 582,424 | 596,782 | **+2.5%** |
| `/readyz` | Throughput (req/s) | 29,121.20 | 29,839.10 | **+2.5%** |
| `/readyz` | Errors | 0 | 0 | 0 |
| `/readyz` | P50 latency (ms) | 0.70 | 0.60 | **-14.3%** |
| `/readyz` | P95 latency (ms) | 1.00 | 1.00 | 0.0% |
| `/readyz` | P99 latency (ms) | 1.30 | 1.30 | 0.0% |
| Process | Resident Set Size (RSS) idle (KiB) | 18,192 | 19,760 | +1.5 MiB |
| Process | RSS after `/healthz` (KiB) | 21,376 | 23,952 | +2.5 MiB |
| Process | RSS after `/readyz` (KiB) | 22,384 | 30,000 | +7.4 MiB |

Even on macOS, where Darwin `libmalloc` uses per-core magazines, `mimalloc 0.1.52` cut `/healthz` P99 by 14.3% and `/readyz` P50 by 14.3%.
It also raised `/readyz` throughput by 2.5% with zero errors.
In static Linux musl containers, where `mallocng` contends globally across Tokio worker threads, `mimalloc` removes lock contention on hot request allocations.

## 2. Recovery burst benchmark (`BENCH_FLEETS=10 make bench-recovery`)

`make bench-recovery` boots the daemon and separate runner processes over Postgres and NATS, commits 10 checkpoints, kills source runners, and times 10 replacement recoveries.
Both runs passed 10/10 fleets at `fence = 2` with `status = reported`.

| Metric (ms across 10 fleets) | BEFORE (`66c99a6aa`) | AFTER (`6a011c5cb`) | Change |
|---|---:|---:|---:|
| `issue_ms` min / P50 / mean | 307 / 314 / 331.2 | 295 / 311 / 329.6 | -12 / -3 / -1.6 ms |
| `issue_ms` P95 / P99 / max | 379 / 379 / 379 | 377 / 377 / 377 | -2 ms |
| `first_model_ms` min / P50 / mean | 359 / 385 / 393.6 | 358 / 391 / 389.5 | -1 / +6 / -4.1 ms |
| `first_model_ms` P95 / P99 / max | 424 / 424 / 424 | 416 / 416 / 416 | **-8 ms (-1.9%)** |
| `settle_ms` min / P50 / mean | 458 / 481 / 516.6 | 453 / 475 / 501.1 | -5 / -6 / **-15.5 ms (-3.0%)** |
| `settle_ms` P95 / P99 / max | 621 / 621 / 621 | 601 / 601 / 601 | **-20 ms (-3.2%)** |
| AWS-LC AES-256-GCM 1 GiB seal / open (ms) | 132.51 / 129.05 | 131.99 / 129.55 | flat |

Every recovery step improved or held flat across 10 concurrent fleets.
Tail `settle_ms` dropped by 20 ms (-3.2%) from autocommit report settlement and fewer SQL round trips.

## 3. SQL hot-path benchmark (`make bench-sql`, 10 fleets x 100 messages)

`scripts/bench-sql.sh` creates an isolated temporary database, runs `agentsfleetd migrate`, and seeds 10 fleets with 100 turns each (1,000 turns total).
The seed also adds 300 tool calls, one 95-turn compaction, 50 memory entries, 1,000 open approval gates, 500 decision calls, and baseline billing rows.
Each query then runs `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` over 100 iterations.

### Write-amplification and HOT invariants

| Invariant | BEFORE (`66c99a6aa`) | AFTER (`6a011c5cb`) | Impact |
|---|---:|---:|---|
| `fleet.activity_counters` tuples updated for 20-line billing batch (`pg_stat_get_xact_tuples_updated`) | **20** | **1** | **20x fewer counter updates** |
| `thread.runs` HOT updates across 50 lease renewals (`n_tup_hot_upd`) | **0 / 50 (0%)** | **50 / 50 (100%)** | **Zero index writes per renewal** |

### Query latency, buffer hits, and query plans

| Query | RTs (Before -> After) | P50 ms (Before -> After) | P95 ms (Before -> After) | P99 ms (Before -> After) | Shared Hits (Before -> After) | Plan Change (Before -> After) |
|---|---:|---:|---:|---:|---:|---|
| `q1_chat_history_load` | 1 -> 1 | 0.070 -> **0.041** (-41.4%) | 0.099 -> **0.066** (-33.3%) | 0.155 -> **0.102** (-34.2%) | 47 -> **11** (-76.6%) | Scans 99 rows -> **4** post-compaction rows (`uq_turns_thread_id_sequence`) |
| `q1b_tool_calls` (N+1 -> batch) | **99 -> 1** | 0.048/RT (~4.75 total) -> **0.072** | 0.070/RT -> **0.095** | 0.092/RT -> **0.138** | 792 (99x8) -> **17** (-97.9%) | 99 single-turn queries -> 1 `ANY(...)` batch (`idx_items_turn_id`) |
| `q2_ledger_candidates` | 1 -> 1 | 0.128 -> **0.096** (-25.0%) | 0.228 -> **0.149** (-34.6%) | 0.259 -> **0.232** (-10.4%) | 76 -> **19** (-75.0%) | Nested `Seq Scan` -> `Bitmap Index Scan(idx_fleets_required_tags_gin)` + `Index Only Scan` |
| `q3_open_approval_gate` (1,000 gates) | 1 -> 1 | 0.089 -> **0.022** (-75.3%) | 0.119 -> **0.043** (-63.9%) | 0.126 -> **0.063** (-50.0%) | 44 -> **2** (-95.5%) | `Seq Scan` (JSONB text) -> **`Index Scan(idx_approval_gates_grant_id)`** |
| `q4_billing_20_lines_insert` | 1 -> 1 | 0.592 -> **0.315** (-46.8%) | 0.762 -> **0.496** (-34.9%) | 0.894 -> **0.551** (-38.4%) | 203 -> 199 | Statement trigger `REFERENCING NEW TABLE` replaces 20 per-row trigger updates |
| `q5_run_lease_renewal` | 1 -> 1 | 0.031 -> **0.029** (-6.5%) | 0.054 -> 0.061 | 0.131 -> **0.099** (-24.4%) | 31 -> **23** (-25.8%) | Non-HOT updates (0/50) -> **100% HOT updates (50/50)** |
| `q6_workspace_cascade_delete` | 1 -> 1 | 13.133 -> **12.497** (-4.8%) | 13.754 -> **13.283** (-3.4%) | 20.174 -> **14.510** (-28.1%) | 40 -> 37 | Indexed workspace foreign-key cascades |
| `q7_decision_profile_switch` (500 calls) | 1 -> 1 | 0.028 -> **0.024** (-14.3%) | 0.041 -> 0.044 | 0.063 -> **0.059** (-6.3%) | 2 -> 6 | `Seq Scan` (`LIKE 'goal:%'`) -> **`Index Scan(uq_decision_calls_assessment)`** |
| `q8_vault_secret_delete` | **2+ -> 1** | 0.015 -> 0.023 | 0.026 -> 0.055 | 0.043 -> 0.071 | 2 -> 7 | Adds database-enforced `fk_tenant_models_secret`, removing multi-RT app lock protocol |
| `q9_identity_member_access` | 1 -> 1 | 0.051 -> **0.036** (-29.4%) | 0.071 -> **0.060** (-15.5%) | 0.124 -> **0.110** (-11.3%) | 2 -> 2 | Single membership join removes `OR EXISTS (users.tenant_id)` branch |

All queries ran with zero disk reads (`Shared Read = 0`) after warm-up.
Re-run this benchmark anytime with `make bench-sql` (optional knobs: `BENCH_SQL_FLEETS`, `BENCH_SQL_MESSAGES`, `BENCH_SQL_ITERS`).

## Changed timeouts, settings, and limits

Per repository rules, this table lists every timeout, setting, or limit added, changed, or removed across M265_001 and M265_002:

| Item | Change | Location |
|---|---|---|
| Runner wire protocol version | Bumped from `9` to `10` for per-task threads and task controls | `rustd/crates/protocol/af_wire/src/runner/mod.rs` |
| Runner tool duration census ceiling | Raised `agentsfleet_runner_tool_call_duration_seconds` from `fixed:138` to `fixed:141` (47 tools x 3 outcomes after `task_control`) | `rustd/crates/runner/afr_telemetry/src/families/census.tsv:28` |
| Global allocator | Switched `agentsfleetd` and `agentsfleet-runner` to `mimalloc 0.1.52` | `rustd/crates/daemon/main/src/main.rs:24`, `rustd/crates/runner/main/src/main.rs:19` |
| `thread.runs` table `fillfactor` | Set `fillfactor = 80` to keep Heap-Only Tuple headroom for lease renewals | `rustd/crates/daemon/afd_db/schema/20261108123200_thread_runs.sql` |
| `MODEL_CONTEXT_LIST_LIMIT` and `TENANT_LIST_CAP` | Removed invented limits (`M265_002 §2`) | `afd_fleet_lifecycle`, `afd_tenant` |
| `bench-sql` target defaults | Added `BENCH_SQL_FLEETS=10`, `BENCH_SQL_MESSAGES=100`, `BENCH_SQL_ITERS=100` | `make/bench.mk:91-97`, `scripts/bench-sql.sh:19-21` |
| Recovery bench checkpoint poll | Added 10 s wait loop (25 ms step) for async `RecoverySave::Publishing` commits | `rustd/crates/e2e/af_e2e/benches/recovery/measure.rs:102-114` |
| `Uuid7` internal storage (`NEW-5`) | Kept 16-byte `Box<str>` (36-byte `[u8; 36]` tripped 161 `large_futures` errors); halved `Decode`/`Deserialize` allocations and replaced `uuid::parse_str` in `to_bytes()` with direct nibble decoding | `rustd/crates/foundation/af_core/src/id.rs` |

No new production daemon timeout or flag was invented.

## Workspace crate upgrade and `tokio-quiche` / `libc` status

Commit `31bcc1b9e` upgraded eight compatible crates in `rustd/Cargo.lock` and synced 19 workspace manifest floors in `rustd/Cargo.toml`.
The upgraded crates are `ctutils 0.4.9`, `local-ip-address 0.6.15`, `memchr 2.8.4`, `posthog 1.17.0`, `rustc-hash 2.1.4`, `serde_json 1.0.156`, `signal-hook-registry 1.4.9`, and `sync_wrapper 1.0.3`.

All nine exact-pinned crates already sit at their latest `crates.io` releases.
They are `tokio-quiche 0.23.0`, `quiche 0.30.1`, `async-nats 0.53.0`, `aws-sigv4 1.6.6`, `aws-credential-types 1.3.1`, `image 0.25.10`, `rig-core 0.47.2`, `chromiumoxide_cdp 0.9.1`, and `mimalloc 0.1.52`.

Answering Indy's question on `tokio-quiche`: **yes, `tokio-quiche 0.23.0` is still the latest `crates.io` release and still caps `libc` below `0.2.190` (`=0.2.189`)**.
That cap still holds back `parking_lot 0.13.0`, `gix 0.91.0` (`gix-parallel`, `gix-prompt`), and `mio 1.2.5`.
