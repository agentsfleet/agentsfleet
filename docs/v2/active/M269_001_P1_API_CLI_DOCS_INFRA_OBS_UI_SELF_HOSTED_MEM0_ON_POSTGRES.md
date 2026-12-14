<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M269_001: Self-hosted Mem0 backed by Postgres pgvector with incremental turn-settle extraction

**Prototype:** v2.0.0

**Milestone:** M269

**Workstream:** 001

**Date:** Dec 10, 2026

**Status:** IN_PROGRESS

**Priority:** P1, replaces substring-only memory recall and 72-hour daily expiry with semantic recall and automatic fact superseding on Postgres

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B1, Milestone Set 2 (`M269`)

**Depends on:** `M268_003`, lands on the same combined `feat/wave-m268-m269-autonomy` Pull Request (`PR`)

**Provenance:** Large Language Model (`LLM`) drafted (Gemini 4 Neon, Dec 10, 2026) from Indy's decision to self-host Mem0 on Postgres and `origin/main` at `d24762c10`

**Canonical architecture:** `docs/architecture/memory.md`; `docs/architecture/datastore_scaling.md`

---

## Overview

**Goal (testable):** `integration_hybrid_reconciles_add_update_delete_and_scrubs_secrets`: settling a fleet turn asynchronously extracts facts into Postgres `pgvector` + `GIN` hybrid memory (`PgHybridBackend`), immediately supersedes contradicted facts, returns semantically ranked recall on `memory_recall`, keeps pinned `identity` and `rules` in Postgres, removes the 72-hour `DAILY_RETENTION` sweep, and erases all memory rows when a fleet or workspace is deleted.

**Problem:** Today `agentsfleet` memory (`afd_memory`) has three severe User Experience (`UX`) gaps: (1) nothing is learned automatically unless the model explicitly calls `memory_store`, (2) `daily` entries silently expire and delete after 72 hours (`DAILY_RETENTION` in `afd_memory/src/window.rs`), and (3) `memory_recall` is pure case-insensitive substring matching with zero semantic ranking or contradiction superseding.

**Solution summary:** Run native Rust hybrid memory (`PgHybridBackend` in `afd_memory`) directly on our existing Postgres 19 cluster (`pgvector` extension, `GIN` `tsvector`, and isolated `memory_runtime` role; replacing the initial external Mem0 FastAPI container prototype in `40a774241a`), backed by the platform administrator workspace vault secret `memory-openai` (`playbooks/lib/platform_secret_sync.sh`) plus local `docker-compose.yml` and `deploy/self-host/compose.yaml` (`pgvector/pgvector:1.0.0-pg19`) (§1). Introduce a thin `MemoryBackend` trait in `afd_memory` with `PgHybridBackend` (HNSW + `GIN` reciprocal rank fusion and `gpt-5.4-nano` single-call fact reconciliation) and a zero-dependency `PgTextBackend` (`tsvector` + `pg_trgm`) fallback, split pinned Postgres `core` entries into `identity` and `rules`, emit `agentsfleet.memory.search_ms` and `agentsfleet.memory.ingest_ms` OpenTelemetry Protocol (`OTLP`) latency histograms, and delete the 72-hour `DAILY_RETENTION` sweep (§2). Run secret-scrubbed async ingestion via `memory.ingest_jobs` on turn settle and durable-task close, enforce workspace scoping and fleet/workspace cascade deletion (`ON DELETE CASCADE` + `23503` purge fencing), and consolidate `memory-elephant` acceptance proofs into `prime-research-chat.spec.ts` (§3).

**Design flow:**

```text
Run start (Down::Run):
  └─ Postgres `memory.entries` (<5 ms) ──► Pinned `identity` + `rules` (never overwritten by async ingest)

Mid-run:
  └─ memory_recall(query) ──► daemon verb ──► PgHybridBackend::search (3 s cap; scoped by workspace_id + fleet_id)
     └─ HNSW pgvector + GIN tsvector RRF (falls back to local GIN FTS if OpenAI unavailable)

Turn settle / durable task close (ASYNC, zero 72-hour cron):
  └─ Report commits ──► memory.ingest_jobs ──► af_secrets::Scrub ──► IngestWorker (15 s cap)
     └─ OpenAI gpt-5.4-nano + text-embedding-3-small ──► ADD/UPDATE/DELETE in Postgres memory.entries
```

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(memory): self-hosted Mem0 on Postgres pgvector with async ingest
- **Intent (one sentence):** Fleets automatically extract, supersede, and semantically recall long-term operational knowledge via self-hosted Mem0 on Postgres without 72-hour deletion cliffs or losing human-auditable pinned rules.
- **Authoring handshake:** Indy ruled (Dec 10, 2026) to pick self-hosted Mem0 backed by Postgres, kill 72-hour distillation, provision Mem0 on the lowest Fly tier just to deploy, and run full-blown soak testing after the single combined PR deploys with `M269` still active.
  ASSUMPTIONS I'M MAKING:
  1. Postgres remains the single durable datastore (`LOCAL.md`): Mem0 uses `VECTOR_STORE_PROVIDER=pgvector` against a dedicated `mem0` schema and `mem0_runtime` role in our Postgres database.
  2. Pinned `identity` and `rules` stay in `memory.entries` (never outsourced to Mem0) so prompt-injected turn data cannot overwrite standing operating directives.
  3. Every payload leaving `agentsfleetd` to Mem0 is scrubbed by `af_secrets::Scrub` first; Mem0 never receives raw credentials or vault secrets.
- **Implementer handshake:** recorded in the Pull Request Session Notes at PLAN, before any edit (`SPEC-HANDSHAKE`).

## Implementing agent — read these first

1. `rustd/crates/daemon/afd_memory/src/lib.rs` — current Postgres memory store and workspace sharing rules.
2. `rustd/crates/daemon/afd_memory/src/window.rs` — `DAILY_RETENTION` (72 hours) to delete and byte-budget window rules.
3. `rustd/crates/runner/afr_agent/src/prompt/mod.rs` — `## Pinned memory` prompt block to split into `identity` and `rules`.
4. `docker-compose.yml` and `deploy/self-host/compose.yaml` — Postgres and service definitions to add `pgvector` and self-hosted Mem0.
5. `docs/architecture/memory.md` — canonical memory documentation.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M269_001_P1_API_CLI_DOCS_INFRA_OBS_UI_SELF_HOSTED_MEM0_ON_POSTGRES.md` | CREATE | This spec |
| `docs/v2/done/` | EDIT | Closed `M268_*` specs from the unified wave PR |
| `rustd/crates/daemon/afd_db/schema/20261210130000_memory_ingest_jobs.sql` | CREATE | Enable `pgvector`, add `embedding`/`content_hash`/`tsv` + HNSW/GIN indexes on `memory.entries`, and create `memory.ingest_jobs` async queue |
| `rustd/crates/daemon/afd_db/schema/20261210140000_schema_optimizations.sql` | CREATE | Tier 1 & Tier 2 Postgres 19 schema/index optimizations (`exec.inbox`, `exec.attempts`, `thread.timers`, missing FK indexes, drop redundant indexes & dead `next_ckpt_gen` column, repoint redundant fleet scope FKs) |
| `rustd/crates/daemon/afd_db/src/migration.rs` | EDIT | Register `20261210120000`, `20261210130000`, and `20261210140000` migrations |
| `rustd/crates/daemon/afd_db/tests/integration_migrate/` | EDIT | Prove `memory_runtime` isolation, `memory.entries` hybrid columns, and `memory.ingest_jobs` grants |
| `./VERSION` | EDIT | Bump repository version to `0.110.0` |
| `rustd/Cargo.toml` | EDIT | Fold `afd_gate` into `afd_fleet` and update compatible workspace crates |
| `rustd/Cargo.lock` | EDIT | Refresh workspace lockfile for updated crates and crate fold |
| `rustd/crates/protocol/af_observability/` | EDIT | Declare and emit `agentsfleet.memory.search_ms`, `agentsfleet.memory.ingest_ms`, and `agentsfleet.mcp.*_ms` OTLP latency histograms |
| `rustd/crates/runner/afr_telemetry/` | EDIT | Route and export runner `agentsfleet.mcp.connect_ms` and `agentsfleet.mcp.call_ms` histograms |
| `rustd/crates/daemon/afd_memory/` | EDIT | Native Rust `PgHybridBackend` (HNSW + GIN RRF + single-call reconciliation + local GIN fallback without key + FK purge fencing), `PgTextBackend`, lease-fenced `IngestWorker`, emit memory search/ingest latency histograms, delete `DAILY_RETENTION` |
| `rustd/crates/daemon/afd_fleet/` | EDIT | Enqueue secret-scrubbed settled turns into `memory.ingest_jobs`, fold `afd_gate` policy/gate modules, enforce strict 3-posture egress, simplify `reap_expired_runs.sql` with Postgres `uuidv7()`, and Turn-1 workspace-default minting |
| `rustd/crates/daemon/afd_gate/` | DELETE | Folded into `afd_fleet` (`policy/` + `gate/`) and `af_core::repair` |
| `rustd/crates/foundation/af_core/` | EDIT | Host `repair` branch helpers moved from `afd_gate` |
| `rustd/crates/daemon/afd_api_tenant/` | EDIT | Remove `output_*` and `default_http_egress`; mount workspace MCP routes |
| `rustd/crates/daemon/main/src/` | EDIT | Wire vault-backed `VaultMemoryKeySource` (`memory-openai`, zero env vars), supervised `memory:ingest` worker, and symmetric posters |
| `rustd/crates/runner/afr_agent/` | EDIT | KV-cache-ordered generic system prompt (`sections.rs`, pinned vs relevant memory) and lazy MCP `tool_search` |
| `rustd/crates/runner/afr_tools/` | EDIT | Remote MCP `Tools::hold` + `tool_search` + metadata scrubbing; remove `output_set` |
| `rustd/crates/runner/afr_supervisor/` | EDIT | Remove `output_set` verb; support MCP tool search |
| `docker-compose.yml` | EDIT | Upgrade local Postgres to `pgvector/pgvector:1.0.0-pg19` and Mailpit to `v1.34.1` |
| `deploy/self-host/compose.yaml` | EDIT | Upgrade Postgres to `pgvector/pgvector:1.0.0-pg19` and remove retired memory env vars |
| `deploy/mem0/` | DELETE | Replaced by native Rust `PgHybridBackend` in `afd_memory` |
| `deploy/fly/agentsfleetd-dev/fly.toml` | EDIT | Upgrade `agentsfleetd-dev` VM sizing to `performance-2x` / `4gb` and document PgBouncer `:6432` vs direct `:5432` pool split |
| `deploy/fly/` | DELETE | Remove obsolete external Mem0 Fly configs |
| `tests/fixtures/fleets/` | EDIT | Consolidate 15 prime fixtures into 4 composite fleets (`research-chat`, `vault-sandbox`, `autonomy-tasks`, `live-connectors`) |
| `make/acceptance.mk` | EDIT | Point `acceptance-execution` to `research-chat` |
| `.github/workflows/deploy-dev-acceptance.yml` | EDIT | Update live connector fixture comments to `live-connectors.json` and `autonomy-tasks.json` |
| `playbooks/lib/` | EDIT | Add `notion-mcp-app`, `sentry-mcp-app`, `memory-openai`, Linear `signing_secret`, and shared `pgvector/pgvector:1.0.0-pg19` client runner |
| `playbooks/SELF_HOST.md` | EDIT | Update first-fleet walkthrough to `research-chat` |
| `docs/architecture/` | EDIT | Document native Postgres 19 hybrid memory, trim user-facing duplication, and align fixture links with the 4 composite fleets |

## Applicable Rules

- **`domains/sql.md`** (`SGR`, `SQL-ID`, `SQL-ROLE`) — Isolated `memory_runtime` role with zero grants on `vault`, `identity`, `billing`, or `thread` schemas; `Uuid7` keys on `memory.ingest_jobs`.
- **`domains/auth.md`** (`AUTH-SECRET`, `AUTH-NOLOG`) — OpenAI memory key stored in platform administrator workspace vault secret `memory-openai`; `af_secrets::Scrub` runs before every `PgHybridBackend` ingest call.
- **`languages/rust.md`** — `ERR-RS`, `af_core::error_shell!`, `error_lifts!`, bounded `reqwest` timeouts (no unbounded vendor calls).
- **`tests.md`** — `TCF`, `TEST-PARTIAL`, `SPEC-E2E`.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all`, `make test-unit`, `make test-integration` | yes | `make test-unit` uses `PgTextBackend` / mock HTTP; `make test-integration` runs native `PgHybridBackend` against `pgvector/pgvector:1.0.0-pg19` |
| `make check-playbooks` (`deploy/**`, `playbooks/**`) | yes — `deploy/fly/agentsfleetd-dev/fly.toml` and `playbooks/lib/` | Verify Fly configs and vault sync scripts pass playbook/deploy static checks |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | Split `backend/mod.rs`, `backend/hybrid/`, `backend/pg_text.rs`, and `ingest/worker.rs` |

## Prior-Art / Reference Implementations

- **Reference:** `rustd/crates/daemon/afd_outbound/src/worker/` — mirror the Postgres-backed async worker claim, backoff, and abandon pattern for `memory.ingest_jobs`.

## Sections (implementation slices)

### §1 — Native Postgres `pgvector` + `GIN` Hybrid Stack and Role Isolation

Configure `pgvector` and `GIN` `tsvector` indexes directly on `memory.entries` plus `memory.ingest_jobs` in Postgres 19 with isolated `memory_runtime` role privileges (zero grants on `vault`, `identity`, `billing`, or `thread` schemas). Replaced external Mem0 FastAPI containers (`deploy/mem0/` deleted) with native Rust `PgHybridBackend` in `afd_memory` backed by `memory-openai` in the platform administrator workspace vault (`playbooks/lib/platform_secret_sync.sh`).

- **Dimension 1.1** — DONE. `memory_runtime` cannot read `vault.*` or `identity.*` tables → Test `integration_memory_pgvector_role_isolation` (integration, `afd_db/tests/integration_migrate/roles.rs:185`).
- **Dimension 1.2** — DONE. Native `PgHybridBackend` stores `pgvector` embeddings + `GIN` `tsvector` rows in Postgres and round-trips hybrid RRF semantic + exact recall → Test `integration_hybrid_rrf_semantic_and_exact_gin_recall` (integration, `afd_memory/tests/integration_hybrid.rs:196`).

### §2 — `MemoryBackend` Trait, Structured Pinned Core, and Removing 72-Hour Expiry

Add `MemoryBackend` in `afd_memory` with `PgHybridBackend` (3 s mid-run `memory_recall` timeout, 15 s async ingest timeout, `gpt-5.4-nano` reconciliation + `text-embedding-3-small` embeddings) and `PgTextBackend` (`tsvector` + `pg_trgm`). Delete `DAILY_RETENTION` (72 hours) from `afd_memory/src/window.rs` and `postgres/`. Split pinned prompt entries into `identity` and `rules` blocks in `afr_agent/src/prompt/`. Emit `agentsfleet.memory.search_ms` and `agentsfleet.memory.ingest_ms` OpenTelemetry Protocol (`OTLP`) histograms through `af_observability::producers::memory`.

- **Dimension 2.1** — DONE. Memories older than 72 hours are never swept or deleted → Test `should_not_expire_memories_after_72_hours` (unit, `afd_memory/src/window.rs:322`).
- **Dimension 2.2** — DONE. Semantic recall matches paraphrased operational facts via hybrid `pgvector` + `GIN` RRF → Test `integration_hybrid_rrf_semantic_and_exact_gin_recall` (integration, `afd_memory/tests/integration_hybrid.rs:196`).
- **Dimension 2.3** — DONE. When embeddings or OpenAI fail or degrade, recall falls back gracefully to Postgres `GIN` full-text search and pinned core while logging `memory_backend_degraded` without failing chat → Test `integration_hybrid_fts_fallback_update_delete_and_purge` (integration, `afd_memory/tests/integration_hybrid_edges.rs:300`) and `integration_hybrid_supports_zero_key_local_fts` (`afd_memory/tests/integration_hybrid.rs:567`).

### §3 — Async Turn-Settle Ingestion, Secret Scrubbing, Workspace Isolation & Cascade Delete

Enqueue secret-scrubbed settled turns into `memory.ingest_jobs`, woken by NATS notify with lease-fenced claim/reclaim (`IngestWorker`). Run `af_secrets::Scrub` before enqueuing and scope strictly by daemon-derived `workspace_id` and `fleet_id`. Rely on Postgres `ON DELETE CASCADE` plus `23503` FK purge fencing when a fleet or workspace is deleted. Consolidate `memory-elephant` acceptance proofs into `prime-research-chat.spec.ts`.

- **Dimension 3.1** — DONE. Contradicting an earlier fact supersedes the stale row (`ADD`/`UPDATE`/`DELETE`) on turn settle and recalls the updated fact → Test `integration_hybrid_reconciles_add_update_delete_and_scrubs_secrets` (integration, `afd_memory/tests/integration_hybrid.rs:302`) and `integration_hybrid_reconciles_old_fact_past_newest_thirty` (`afd_memory/tests/integration_hybrid.rs:520`).
- **Dimension 3.2** — DONE. A workspace secret appearing in a turn is scrubbed before ingest → Test `should_scrub_secrets_before_backend_ingest` (unit, `afd_memory/src/backend/mod.rs:251`) and `integration_hybrid_reconciles_add_update_delete_and_scrubs_secrets` (`afd_memory/tests/integration_hybrid.rs:302`).
- **Dimension 3.3** — DONE. Workspace A cannot search or read Workspace B memories → Test `integration_hybrid_enforces_tenant_isolation_and_pinned_priority` (integration, `afd_memory/tests/integration_hybrid.rs:400`).
- **Dimension 3.4** — DONE. Deleting a fleet cascades and fences concurrent writes, erasing all rows and vectors → Test `integration_hybrid_fts_fallback_update_delete_and_purge` (integration, `afd_memory/tests/integration_hybrid_edges.rs:300`).

## Interfaces

- `agentsfleetd.toml` `[memory.hybrid]` (`rustd/crates/daemon/main/src/config/settings/memory.rs`): `openai_base_url` (`https://api.openai.com/v1`), `llm_model` (`gpt-5.4-nano`), `embed_model` (`text-embedding-3-small`), `recall_timeout_ms` (`3000`), `ingest_timeout_ms` (`15000`).
- Platform vault secret `memory-openai` (`api_key`) synced by `playbooks/lib/platform_secret_sync.sh`.

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| Embedding or LLM endpoint slow/unavailable | capacity | Network blip, 429, or timeout | Recall degrades to Postgres `GIN` FTS + pinned core; ingest retries with backoff; logs `memory_backend_degraded` | `integration_hybrid_fts_fallback_update_delete_and_purge`, `integration_memory_ingest_nats_wake_backoff_and_claim_reclaim` |
| Secret inside turn text | security | Secret echoed in user or tool text | `af_secrets::Scrub` strips static secrets into `ScrubbedTurn` before queueing or LLM call | `should_scrub_secrets_before_backend_ingest` |
| Cross-workspace memory bleed | security | Query omits `workspace_id` | Daemon always binds `workspace_id` and `fleet_id` from verified run scope | `integration_hybrid_enforces_tenant_isolation_and_pinned_priority` |
| Orphaned vectors after fleet delete | security | Fleet deleted while ingest worker runs | `ON DELETE CASCADE` erases rows; worker catches Postgres `23503` and drops stale insert | `integration_hybrid_fts_fallback_update_delete_and_purge` |
| `memory_runtime` privilege escalation | security | Role queries tenant or vault tables | Postgres role grants restricted strictly to `memory` schema | `integration_memory_pgvector_role_isolation` |

## Invariants

1. Semantic extraction (`PgHybridBackend`) never holds authority over fleet grants or pinned `rules` — enforced by loading `identity`/`rules` strictly from `memory.entries` and `ExecutionPolicy` strictly from `afd_fleet` (where `afd_gate` folded in `40a774241a`).
2. Zero un-scrubbed turn content reaches the semantic memory backend — enforced by requiring `ScrubbedTurn` newtype as the sole input to `MemoryBackend::ingest_turn`.

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `agentsfleet.memory.search_ms` | operator | `memory_recall` queries semantic backend (daemon cumulative `f64` `ms` histogram) | `backend`, `outcome` | no query text, hit count, or memory content | `memory_search_and_ingest_latency_reach_the_exporter`, `integration_recall_and_ingest_emit_latency_histograms` |
| `agentsfleet.memory.ingest_ms` | operator | Async ingest job reconciles settled turn (daemon cumulative `f64` `ms` histogram) | `backend`, `outcome` | no turn text or extracted facts | `memory_search_and_ingest_latency_reach_the_exporter`, `integration_recall_and_ingest_emit_latency_histograms` |
| `agentsfleet.mcp.probe_ms` | operator | Daemon probes remote MCP server (daemon cumulative `f64` `ms` histogram) | `outcome` | no endpoint URL, server slug, or credentials | `mcp_probe_latency_reaches_the_exporter`, `integration_mcp_probe_emits_latency_histogram` |
| `agentsfleet.mcp.connect_ms` | operator | Runner connects and lists remote MCP server tools (runner delta `f64` `ms` histogram) | `outcome` | no endpoint URL, server slug, or credentials | `shared_mcp_observations_reach_the_runner_recorder`, `mcp_connect_and_call_emit_latency_observations` |
| `agentsfleet.mcp.call_ms` | operator | Runner executes a remote MCP tool call (runner delta `f64` `ms` histogram) | `outcome` | no tool arguments, output, or credentials | `shared_mcp_observations_reach_the_runner_recorder`, `mcp_connect_and_call_emit_latency_observations` |
| `memory_backend_degraded` | operator | Semantic backend timeout or error triggers fallback | `operation`, `error_code` | no credentials or payload | `integration_hybrid_fts_fallback_update_delete_and_purge` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | 72-hour `DAILY_RETENTION` removed (§2) | `git grep -n -w DAILY_RETENTION rustd/` | exit 1 (0 matches) | P0 | ✅ `0 matches` on `main` (`06554060d3`) |
| R2 | Role isolation, semantic recall, superseding, and delete purge pass (§1–§3) | `make test-integration` | exit 0 | P0 | ✅ `1,781 passed + 3 exclusive` (`orly gate pr`, `07f1f1f7e9`; includes `integration_memory_pgvector_role_isolation`, `integration_hybrid*`, `integration_memory_metrics`) |
| R3 | Graceful degrade and secret scrubbing pass (§2–§3) | `make test-unit` | exit 0 | P0 | ✅ `6,646 Rust + 6,850 TS/CLI` (`orly gate pr`, `07f1f1f7e9`; includes `should_scrub_secrets_before_backend_ingest`, `should_not_expire_memories_after_72_hours`, `default_llm_model_uses_active_nano_tier`) |
| R4 | `memory-elephant` fixture passes acceptance (§3) | `make acceptance SUITE=all` | exit 0 | P0 | ❌ PARTIAL — `prime-research-chat.spec.ts:242` (`7/7`, consolidating `memory-elephant`) passed live across deploys `49158181748`, `49164965831`, `49177036080` + live `m269-memory-recall-proof` (`p50=175 ms`, `p95=242.5 ms < 350 ms`) + 10-fleet soak (`955/956 ok` ingests); full `SUITE=all` fails solely on unrelated `prime-live-connectors:92` (`af_secrets` Slack masking) and `prime-release-scout:206` (trace truncation) |
| S1 | Declared lint, unit, and version checks green | `make lint-all && make test-unit && make check-version` | exit 0 | P0 | ✅ passed (`orly gate pr`, `07f1f1f7e9`, `0.110.0`) |
| S2 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | ✅ `no leaks found` (`orly gate pr` + CI `gitleaks`) |

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| `DAILY_RETENTION` | `git grep -n -w "DAILY_RETENTION" rustd/` | no output |

## Out of Scope

- Cloud-hosted closed-source memory vendors (Supermemory commercial tier, Zep Cloud, Backboard.io).
- Scheduled 72-hour batch distillation jobs (explicitly rejected by Indy).

---

## Product Clarity (authoring record)

1. **Successful user moment** — A user tells a fleet *"staging moved to eu-west"* in ordinary conversation without saying "remember this", and weeks later asks *"where do we deploy staging?"* and gets the updated answer immediately.
2. **Preserved user behaviour** — **Remembers** in the fleet sidebar keeps showing human-auditable pinned directives with one-click delete.
3. **Optimal-way check** — Self-hosting Apache-2.0 Mem0 directly on our Postgres (`pgvector`) delivers automatic fact extraction, deduplication, and semantic recall without building a custom memory pipeline or adding a second datastore.
4. **Rebuild-vs-iterate** — Iterate behind a thin `MemoryBackend` trait in `afd_memory` while keeping `memory.entries` for pinned `identity`/`rules`.
5. **What we build** — Self-hosted Mem0 deployment on Postgres `pgvector`, `MemoryBackend` trait, async turn-settle ingestion with scrubbing, delete cascade, and `memory-elephant` fixture.
6. **What we do NOT build** — No 72-hour cron distillation, no external closed-source vendor lock-in, no separate Qdrant/Neo4j cluster.
7. **Fit with existing features** — Makes event-triggered turns (which do not load prior chat transcripts) retain operational context automatically; must not add tail latency to `fleet.delivery` (protected by 500 ms seed timeout + graceful degrade).
8. **Surface order** — Backend + infra first; existing `memory_recall` tool and **Remembers** panel stay compatible.
9. **Dashboard restraint** — Keep **Remembers** focused on pinned `identity`/`rules` without flooding the sidebar with raw vector chunks.
10. **Confused-user next step** — If a fleet forgets a fact while Mem0 is degraded, operator logs surface `memory_backend_degraded` with exact error code.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** Infra/role isolation (§1), `MemoryBackend` trait + killing 72-hour sweep (§2), async ingest + scrubbing + cascade delete (§3).
- **Alternatives considered:** Supermemory.ai (closed-source core, commercial self-host) and building custom Postgres embeddings + extraction prompts from scratch; Indy chose self-hosted Mem0 backed by Postgres.
- **Patch-vs-refactor verdict:** an additive **patch** behind `afd_memory` that keeps runner memory tools unchanged.

## Discovery (consult log)

- **Consults** — Dec 10, 2026: Owner rulings locked:
  > Owner (Indy, Dec 10, 2026 21:27): "Milestone set 2: i think we will pick Mem0 - self hosted and it is backed by postgres." — context: self-hosted Mem0 + `pgvector` in `M269_001`.
  > Owner (Indy, Dec 10, 2026 21:41): "pick the lowest just to deploy we can deploy the milestone sets + astra and then do the full blown testing." — context: `shared-cpu-1x` / `1gb` initial Fly sizing for Mem0.
- **Architecture pivot (`40a774241a`)** — Replaced the initial external Mem0 FastAPI container (`deploy/mem0/` deleted) with native Rust `PgHybridBackend` directly inside `afd_memory` on Postgres 19 `pgvector` + `GIN` `tsvector` + `memory_runtime`, eliminating the separate Fly sidecar while preserving Postgres-only durability and OpenAI fact reconciliation.
- **Model reviews** — External Elephant-Goldfish Model (`EGM`) review: not run before initial `M269_001` implementation (`6d1f9963d1`, `40a774241a`). Completed `M269_001` reviews: PR #914 gstack `/review`, Gemini 4 Neon (`gemini-4-neon-xhigh`), 1 pass (`2a0f47ddd7` / `6e6e10a41f`): 3 findings (1 P1, 2 P2), 3 fixed, 0 declined; PR #914 `orly-standards-reviewer`, Gemini 4 Neon (`gemini-4-neon-xhigh`), final receipt `6e6e10a41f`: 336 rules checked, 0 findings (after 14 prior findings fixed); close-out branch `orly-standards-reviewer`, Gemini 4 Neon (`gemini-4-neon-xhigh`), rounds #1–#2 (`ac42623570`, `52fb4cccef`): 6 findings (1 major, 5 nits), 6 fixed, 0 declined; close-out branch gstack `/review`, Gemini 4 Neon (`gemini-4-neon-xhigh`), rounds #1–#2 (`52fb4cccef`, `dafa79cf58`): 4 findings (2 P1, 2 P2), 4 fixed, 0 declined.
- **Hosted dev close-out verification, Dec 14, 2026.**
  - **Fly sizing & pooler:** `agentsfleetd-dev` (`48ee32df500958`, `iad`) verified live at `performance-2x` / `4096 MB` (`/readyz` HTTP 200); `DATABASE_URL_API` connects on PlanetScale PgBouncer `:6432` and `DATABASE_URL_MIGRATOR` directly on `:5432`.
  - **OTLP latency histograms & live bug catch (PR #914 `06554060d3` + PR #915 `f17887bbbd`):** The new `agentsfleet_memory_ingest_ms` histogram in Grafana Cloud Mimir caught 26 of 26 `outcome="bad_response"` failures on `dev` caused by OpenAI deprecating `gpt-4.1-nano` (HTTP 404 `model_not_found`). PR #915 switched `DEFAULT_LLM_MODEL` to `"gpt-5.4-nano"` (`rustd/guffbolt-ai/catalog/openai.json:20`), after which live `agentsfleet_memory_ingest_ms` shifted to `955 ok` / `1 unavailable` / `0 bad_response` across deploy `49177036080` and 10-fleet soak `49179212430` (`p50 = 927.1 ms`, `p95 = 2,346.3 ms`, `p99 = 2,494.0 ms`).
  - **Live semantic superseding & recall (`m269-memory-recall-proof`):** Superseding `us-east-1` → `eu-west-2` updated the existing semantic fact in place; 5 explicit `memory_recall` calls (including paraphrased `"deployment infrastructure location"`) returned the superseded `pgvector`+`GIN` facts with `agentsfleet_memory_search_ms` in Grafana Cloud Mimir at `count = 5`, `p50 = 175.0 ms`, `p95 = 242.5 ms` (`< 350 ms`), `p99 = 248.5 ms`.
  - **Grafana-only zero-idle audit (`00:13:18Z`–`00:18:18Z`, >7 min post-soak):** `agentsfleet_memory_ingest_ms_count`, `agentsfleet_run_polls_total`, `agentsfleet_run_poll_candidates_scanned_total`, `agentsfleet_fleet_delivery_stage_seconds_count`, and Loki streams all dropped to `0` when idle; DB pool settled at `13/128` open (`0` used, `0` waiting) and daemon RSS at `130.0 MiB` / `4,096 MiB`. Remaining `93.75` pool acquires / 5 min were attributed via Grafana to Fly `GET /readyz` (`+20`), runner HTTP/3 heartbeats (`~+67.5`), and `expiry_reaper` timer (`+6.25`); `integration_idle_daemon_zero_background_queries` passed locally. Note: `pg_stat_*` is not exported to `grafanacloud-prom` (`0` series), flagged in Indy's Grafana instrumentation gap table. Stays in `docs/v2/active/` solely because `R4` Verify specifies `make acceptance SUITE=all` (`exit 0`), pending either full `SUITE=all` green or owner sign-off to scope `R4` to `prime-research-chat.spec.ts`.
- **Open blockers** — `R4` (`make acceptance SUITE=all` fails solely on unrelated `prime-live-connectors:92` `af_secrets` Slack masking and `prime-release-scout:206`); all `M269_001` features (`CREATE EXTENSION vector`, `memory_runtime`, `PgHybridBackend`, `memory-elephant` in `prime-research-chat.spec.ts`, live recall & soak ingest) are verified live on `dev`.
- **Deferrals and transfers** — Combined post-deploy soak (`M269_002` §4) remains tracked in `docs/v2/active/M269_002_P1_API_CLI_DOCS_INFRA_OBS_UI_SYMMETRIC_INBOUND_OUTBOUND_CONNECTORS.md`.
