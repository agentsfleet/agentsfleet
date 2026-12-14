<!--
SPEC AUTHORING RULES (the one comment that survives):
- The spec standard (spec.md) holds every rule. Each tpl: comment names the
  rules that govern its section; delete it once the section is filled.
- Body order is the implementing agent's read order.
- No time or effort estimates, owners or implementation dates (SPEC-ESTIMATE).
-->

# M259_001: Any fleet on any model searches the web, reads a page and acts on one, inside its network policy

**Prototype:** v2.0.0

**Milestone:** M259

**Workstream:** 001

**Date:** Nov 26, 2026

**Status:** IN_PROGRESS

**Progress:** 45 of 45 dimensions complete. Web search, page fetch, redirect approval, save refusal/recovery, Firecracker browser actions, screenshot image gate, and hosted live `prime-research-chat.spec.ts` (`7/7`, consolidating `curious-otter` `:187` and `nosy-magpie` `:242`) passed across deploys `49158181748`, `49164965831`, and `49177036080` (`anthropic/claude-haiku-5-5`). Stays in `active/` solely because `R11` Verify specifies `make acceptance SUITE=all` (`exit 0`), which fails on unrelated `prime-live-connectors:92` (`af_secrets` Slack masking) and `prime-release-scout:206`. [Product PR](https://github.com/agentsfleet/agentsfleet/pull/874) · [M258 merge](https://github.com/agentsfleet/agentsfleet/pull/877) · [Part A close-out PR](https://github.com/agentsfleet/agentsfleet/pull/914)

**Priority:** P1, 13 of the 21 catalogue models offer no search, and every browser call is refused

**Categories:** API, CLI, DOCS, INFRA, OBS, UI

**Batch:** B1. Per Indy on Nov 27, web tools (§§1–5) start on `feat/m259-web-tools` alongside M258. The Firecracker spike (§6) starts after M258 merges. M259_002 opened as B2 after Dimensions 1.7, 9.1, 9.3 and 9.4 passed.

**Depends on:** M258_001 (Firecracker engine), M258_003 (production switch and bubblewrap retirement), and M258_002 (checkpoint behavior), merged at `d16dd891b`. Fleet-chat save notices (§10) use M258_002's saved activity and can proceed independently of the browser spike.

**Provenance:** Originally drafted Nov 26, 2026. Readiness review on Nov 27 compared main at `ece273764` with the compute branch at `46723c018`.

**Canonical architecture:** `docs/architecture/runner_execution.md` §Tool catalog and §Network egress, and `docs/architecture/billing.md`. This spec rewrites their web and browser rows.

---

## Overview

**Goal (testable):** Every model's `web_search` answers through the first working vendor, `web_fetch` and browser reach only what policy admits, and private fleets search nothing.

**Terms.** Rust paths that start with a crate name are under `rustd/crates/<layer>/`; `guffbolt/` and `guffbolt-ai/` are under `rustd/`. L is `/v1/runners/me/runs/{run_id}`.

A **public** fleet has `http_egress` `public` ("Allow all" on); a **private** one has `restricted`, the default at birth. A **vendor** is a web search company the daemon calls with a platform key. The browser is driven over the Chrome DevTools Protocol (CDP).

**Problem:** Read from source.

- **Search is missing on 13 of 21 catalogue models.** `web_search` is a provider-hosted tool sent on Messages and Responses only (`guffbolt-ai/src/wire/request/mod.rs:84-92`). The catalogue holds 4 Messages, 4 Responses, 11 Chat and 2 Gemini rows (`af_observability/src/semconv/model-library-allowlist.json`).
- **Hosted search escapes the fleet's policy.** The provider searches outside `af_egress` (`af_egress/src/lib.rs:1-11`), so a private fleet can still send data to a search engine.
- **A default fleet cannot read the page.** A fleet is born `restricted` (`afd_setup/src/creation/create.rs:273`). Its `allow` holds only approved secrets' hosts and the GitHub API host (`afd_gate/src/policy/shape/mod.rs:36-59`), so `web_fetch` answers `host_not_allowed` (`af_egress/src/policy/mod.rs:198`).
- **The fleet cannot ask for a host.** `request_access` asks for a vault secret or an integration only (`afr_tools/src/verbs/access/mod.rs:1-2,36-44`).
- **`web_fetch` stops at the first redirect** (`guffbolt/src/tools/web/web_fetch.rs:51`) and returns the whole page when `max_chars` is absent (`:66-69`). It drops every JSON for Linked Data (JSON-LD) block, because `html2text` 0.17.4 skips every `<script>` (`src/lib.rs:2062-2070`).
- **Nothing counts a search.** No code in `rustd/` reads or counts one, and `billing.md` names none.
- **Every browser call is refused.** `SandboxEnv` and `LazySandboxEnv` answer "waits for the Firecracker engine" (`afr_tools/src/generic/env/mod.rs:48-49,304`; `generic/env/lazy.rs:95`). The arguments are untyped (`guffbolt/src/tools/browser.rs:59,83,107`), yet every run is offered the three tools (`afd_gate/src/policy/catalog.rs:46-48`).

**Solution summary:**

- **One search tool on every wire.** `web_search` is a guffbolt function tool over a `SearchBackend` trait. Provider-hosted search is deleted from guffbolt-ai, with no alias.
- **Search vendors.** The daemon sends Parallel an explicit `mode: fast` and tries Exa if Parallel is unavailable or fails. It reads each key from the vault of `PLATFORM_ADMIN_WORKSPACE_ID`.
- **The policy decides first.** A private fleet's search and extract are refused before any call. A host the fleet's policy names is read locally, following redirects that are each re-checked.
- **Cost.** The runtime fee covers vendor cost. Reserve each dispatch in Postgres before sending. The per-run count bounds physical requests from above.
- **The fleet can ask for a host,** a person approves it once, and sources reach the thread.
- **Browser.** Typed tools read an accessibility snapshot and act on element references. Firecracker is the only supported engine.

**Unverified.** §6 measures Chromium confinement, transport, image size and recovery on merged M258. Discovery records pending privacy and browser decisions.

**Design flow:**

```
web_search {query} ─► runner SearchBackend ─► POST L/searches ─► daemon: fence · fleet public? · query valid
                         for vendor in [parallel, exa]: cooling or no vault key ─► next
                         commit reservation for run, vendor and operation ─► send one request
                         valid results ─► return · vendor failure ─► next · denied policy, fence, ledger or deadline ─► stop
web_fetch {url} ─► host in the fleet's policy? ─yes─► af_egress local GET, ≤20 redirects, each hop re-admitted
                   │no ─► public: POST L/extracts ─► Parallel full content    private: [network_restricted] names request_access
request_access {host} ─► card ─► Approve ─► NetworkPolicy.allow gains the host
browser_open · browser · screenshot ─► afr_tools RunBrowser ─► CDP over M258's stream into the run's VM
   Chromium in the VM ─► admit each paused request with its actual method, URL and body
                      ─► the engine's egress wall (M258) ─► the page
```

## Rulings

**Ruled by Indy on Nov 26, 2026** (quotes in Discovery).

| # | Ruling |
|---|---|
| Order | Web tools can proceed alongside M258. The Firecracker spike uses the merged M258 engine. |
| Search | Our own function tool `web_search` on every wire, as Amp does. No provider-hosted search is sent. |
| Vendors | Parallel Fast first, Exa search fallback. The platform owns both keys. |
| Private fleets | A `restricted` fleet can neither search nor use a vendor's page reader. |
| Gemini | Google Search grounding stays off; Gemini uses our `web_search`. |
| Cost | The runtime fee, `RUN_NANOS_PER_SEC` = 100,000 nanos (`afd_billing/src/nanos.rs:25`), covers search and extraction. Calls are counted, not billed per call. |
| Browser | Our own tool, "just like our memory tool". The names `browser_open`, `browser` and `screenshot` stay. |
| Pixels | A screenshot is wanted only where text is not enough. |
| Toolbox | The browser acceptance work can use a toolbox up to 425 MB. The existing release still requires inventory, reproducibility, scanning and signing. |

## PR Intent & comprehension handshake

- **PR title (eventual):** feat(web): web_search over several vendors, routed web_fetch, host grants and a browser in the run's VM
- **Intent (one sentence):** Any fleet on any model searches, reads what it found and acts on a page, reaching only what a person allowed.
- **Authoring handshake:** Search works on every model through the daemon. Restricted fleets can request a named host. Browser development targets our own Firecracker after M258 merges.
- **Implementer handshake:** Deliver fleet-controlled search, page reads, host requests and citations on `feat/m259-web-tools`. Use the existing paid runtime and the platform-admin vault. A restricted fleet can request access to a named site. Its search and extraction remain disabled.
- **Build baseline:** §§1–5 started at `ece273764`. M259's product Pull Request landed first at `e4001972f`. M258 then integrated the web changes into runner protocol v8 and the replacement-run replay schema. §6 uses the toolbox and guest at `d16dd891b`.

## Implementing agent — read these first

1. `rustd/crates/harness/af_providers/src/decision/client.rs` — a platform-keyed vendor call whose failure carries `retry_after` (`:132-136`); each vendor module mirrors it.
2. `rustd/crates/runner/afr_tools/src/egress/mod.rs` — local reads re-admit each redirect. The existing connection check synthesizes a GET.
3. `rustd/guffbolt/src/tools/memory/mod.rs` — `MemoryStore` (`:104`) and its typed tools; §7's browser takes the same shape.
4. `rustd/crates/runner/afr_tools/src/verbs/access/mod.rs` — `request_access`, which §4 extends to a host.
5. `docs/v2/reviews/m211-toolbox-spikes.md` — spike S1, why Chromium cannot start in bubblewrap, and the record format §6 mirrors.

## Files Changed (blast radius)

| File | Action | Why |
|------|--------|-----|
| `docs/v2/active/M259_001_P1_API_CLI_DOCS_INFRA_OBS_UI_ANY_MODEL_SEARCHES_READS_AND_BROWSES.md` | CREATE | active implementation spec; moves to `done/` at close |
| `rustd/guffbolt-ai/src/{types/model.rs,types/mod.rs,lib.rs,wire/request/mod.rs,wire/request/tests.rs,wire/route/tests/counting/unsupported.rs}`, `rustd/guffbolt-ai/README.md` | EDIT | §2: `Hosted`, `Request.hosted`, `WEB_SEARCH_MESSAGES` and `fn hosted` deleted |
| `rustd/guffbolt/src/{lib.rs,tools/mod.rs,tools/code.rs,tools/web/**,tools/browser.rs,tools/env/mod.rs,tools/files/image.rs,tools/builder/**}`, `rustd/guffbolt/README.md`, `rustd/guffbolt/examples/fireworks_live.rs`, `rustd/guffbolt/tests/public_api/**` | EDIT/CREATE | §2, §3: `SearchBackend`, `web_search`, routed `web_fetch`; §7: `Backend::Browser`, typed verbs, the shared image fit |
| `rustd/crates/harness/af_providers/src/web/**` | CREATE | §1: the `Vendor` trait, one module per vendor |
| `rustd/crates/harness/af_egress/src/{redirect,error}/**` | EDIT | §3: `MAX_REDIRECTS` 3 to 20; `host_not_allowed` names `request_access` |
| `rustd/crates/protocol/af_wire/src/{activity,access_verb,protocol,paths}/**`, `af_wire/src/web/**` | EDIT/CREATE | §1 verb types; §4 the host request; §5 `sources`; the runner protocol `VERSION` moves once |
| `rustd/crates/daemon/afd_api_runner/src/handler/runner/{web.rs,access.rs}`, `afd_http/src/route/runner.rs`, `afd_api/tests/{route_inventory,route_meta_total}.rs`, `af_wire/src/paths.rs` | CREATE/EDIT | runner routes, inventory and counts |
| `rustd/crates/daemon/afd_fleet/src/run/web/**` | CREATE | §1: fence, network, the vendor walk, the cooldown cache and the count |
| `rustd/crates/daemon/afd_db/schema/20261127164600_thread_run_web_calls.sql`, `rustd/crates/daemon/afd_db/src/migration.rs` | CREATE/EDIT | §1 reserves one row per run, call number, vendor and operation |
| `rustd/crates/daemon/afd_db/schema/20261108122100_connector_integration_grants.sql`, `afd_api_wire/src/grant.rs`, `afd_approval/src/**`, `afd_gate/src/policy/{shape,build}/**` | EDIT | §4: `grant_type` `host` in the comment and the constants; an approved host joins `NetworkPolicy.allow` |
| `afd_gate/src/policy/approved/**`, `afd_fleet/src/{run/access,durable_task/github}/**`, `afd_approval/src/{grant_sql,sql}/**` | EDIT | carry grant kind through request, approval, revoke and credential checks |
| `afd_fleet/src/run/{deliver,message}/mod.rs`, `afd_fleet_lifecycle/src/sql/select_secret_access.sql`, `afd_turns/src/view/sql/insert_access_activity.sql`, `ui/packages/app/components/domain/approvals/AccessRequest.tsx` | EDIT | filter delivered secret names, vault holders, access receipts and card lookup by grant kind |
| `afd_db/schema/20261108125110_thread_items.sql`, `afd_fleet/src/run/sql/**`, `afd_turns/src/view/history/**` | EDIT | persist sanitized sources and return them on reload |
| `af_wire/src/tool_trace/**`, `afd_fleet/src/run/tool_trace/**`, `ui/packages/app/lib/streaming/{fleet-stream-row,fleet-stream-tool-trace}.ts` | EDIT | write and decode the saved trace consumed by the reloaded dashboard |
| `rustd/crates/foundation/af_core/src/{error_code,problem}/**` | EDIT | the new codes in Interfaces, each with its `REGISTRY` row and problem entry |
| `rustd/crates/runner/afr_tools/src/{catalog,runtime,stub,verbs,egress,backed}/**`, `afr_tools/src/run.rs`, `afr_tools/src/generic/{browser/**,env/**,mod.rs}`, `afr_tools/src/sandbox/browser/**` | EDIT/CREATE | §2: `Runtime::Provider` and `HostedToolUnavailable` go; §7, §8: `RunBrowser`, `BrowserSource`, the check; the refusal text goes |
| `rustd/crates/runner/afr_agent/src/{offer,router,loop,engine,ledger,records}/**`, `afr_agent/tests/providers/**` | EDIT | §2: no hosted list; §5: sources on the completed call; §7: the run's `BrowserSource` passed down |
| `rustd/crates/runner/afr_supervisor/src/{browser,client/run_verbs,verbs}/**` | CREATE/EDIT | §1 single-send web verbs, §4 typed access outcomes, §7 browser connection |
| `rustd/crates/runner/afr_engine_firecracker/src/vsock.rs`, `rustd/crates/runner/afr_guest_client/src/**`, `rustd/crates/protocol/af_guest_wire/src/**`, `rustd/crates/guest/{afg_agent,afg_entry}/src/**` | INSPECT | §6 measures Firecracker's vsock route, the client and wire, and the agent with the inner environment in `afg_entry/src/confine/`. The spike determines which paths need a browser transport change. |
| `rustd/crates/runner/afr_engine/src/{engine,warm_slots}/**`, `rustd/crates/runner/afr_engine_firecracker/src/engine/**`, `rustd/crates/runner/afr_supervisor/src/{egress,run_loop}/**` | EDIT | Offer Chromium from the verified toolbox on the public engine plan, bind admitted names, and confirm process exit before final capture. |
| `rustd/crates/e2e/af_e2e/tests/{support/definition_run.rs,integration_runner_schedule_tool.rs,integration_rust_runner_nested.rs,integration_rust_runner_definitions.rs,integration_rust_runner_definitions/ci/tests.rs}` | EDIT | Compare the model's complete tool list for restricted and public Firecracker fixtures. |
| `rustd/crates/e2e/af_e2e/tests/integration_tool_trace{.rs,/sources.rs}` | EDIT/CREATE | Prove a browser click's source survives both dashboard history reads. |
| `rustd/Cargo.toml`, `rustd/Cargo.lock` | EDIT | `chromiumoxide` 0.9.1, the CDP client |
| `scripts/toolbox/**` | EDIT, with Indy's sign-off for any new script | §7: the browser image `[?]` |
| `.github/actions/build-toolbox/action.yml`, `scripts/release_candidate/model.py`, `rustd/crates/runner/main/examples/kernel_lane/toolbox_trials.rs` | EDIT | Apply the approved toolbox size and bound the expanded package inventory. |
| `deploy/local/bootstrap-vault.ts`, `deploy/local/bootstrap.test.ts`, `deploy/local/acceptance.sh` | EDIT | Bootstrap stores each vendor key in the platform-admin workspace. It reads the environment override or the configured development vault. Exa is optional when running locally without that vault. |
| `.github/workflows/acceptance-on-demand.yml`, `.orly/orly.json` (`burst`) | EDIT | Hosted acceptance passes the development vault to bootstrap. The burst configuration uses `op://ZMB_CD_DEV/parallel/credential` and `op://ZMB_CD_DEV/exa/credential`. |
| `ui/packages/app/components/domain/{conversation/summary,approvals,fleet}/**`, `ui/packages/app/lib/**` | EDIT | §4: a host card and "Can access" row; §5: the Sources list |
| `ui/packages/app/components/domain/{activity/messages,conversation/thread}/**`, `ui/packages/app/lib/{streaming,turns}/**`, their tests and `ui/packages/app/tests/{e2e/fleet-chat-save-notices.spec.ts,helpers/save-activity.ts,helpers/fleet-stream-backfill-fixtures.ts}` | EDIT/CREATE | §10 renders save activity from the existing chat stream and stored thread history |
| `docs/human_app.html`, `docs/ux-assets/iana-reserved-domains.png`, `ui/packages/app/tests/e2e/ux-review.spec.ts` | EDIT/CREATE | Show the proposed screenshot thumbnail, viewer and search sources in the Conversation prototype. |
| `cli/src/commands/{grant,approvals}/**`, `cli/test/**` | EDIT | §4: grant and approval lists show a host |
| `tests/fixtures/fleets/{curious-otter,nosy-magpie}.json`, `tests/fixtures/fleets/README.md`, `ui/packages/app/tests/e2e/acceptance/prime-{curious-otter,nosy-magpie}.spec.ts` | CREATE/EDIT | §9: the two end-to-end fleets |
| `public/openapi.json` | EDIT | regenerated with `--no-banner` |
| `docs/architecture/{runner_execution,billing,runner_protocol}.md` | EDIT | the tool rows, the browser, the search cost inside the runtime fee, the new verbs |
| `~/Projects/docs` tool, billing and API pages, `changelog.mdx` | EDIT, on that repository's own branch after merge | the published behaviour |

## Applicable Rules

- **`domains/http.md`, `domains/http-responses.md`, `domains/http-surface.md`** — HTTP-GARDE, HTTP-VALID, HTTP-STATUS, HTTP-429, HTTP-NEWCODE, HTTP-REGISTRY, HTTP-LEAK, HTTP-OPENAPI. **`domains/sql.md`** — SQL-FILE, SQL-COUNTER, SQL-UPSERT, SQL-DEFAULT, TXN. **`domains/auth.md`** — AUTH-NOLOG, AUTH-SECRET, BIL.
- **`languages/rust.md`** — ERR-RS, RS-FROM, RS-MAPERR, RS-SOURCE. **`languages/typescript.md`** — TS-SCHEMA, TS-ERRSTYLE. **`code.md`** — NLG, ORP, NDC for the hosted path and the refusal text; CODE-SEAM; PRI for vendor and page text that reaches a prompt.
- **`tests.md`** — TEST-NEG, TEST-REDGREEN, TEST-COUNTER, TEST-RACE, TEST-INJECT, TCF. **`domains/logging.md`** — LOG-EVENT, LOG-FIELDS, LOG-SECRET. **`domains/architecture.md`** — ARCH-WINS, ARCH-LAND.

## Applicable Gates

| Gate | Fires? | Satisfaction strategy |
|------|--------|-----------------------|
| `make lint-all` | yes | fix the code; `cargo shear` and both standalone crates stay clean |
| `make test-unit` | yes | guffbolt, guffbolt-ai, `afr_tools`, `afr_agent`, app and CLI Dimensions, against fake vendors and a fake CDP endpoint |
| `make test-integration` | yes | every daemon Dimension, against fake vendor servers |
| OpenAPI drift and `INVENTORY` counts | yes | regenerate with `--no-banner`; update both route files |
| `make check-version` | yes | the runner protocol `VERSION` and the published crates move as the gate requires |
| `af_e2e/tests/layers.rs` | yes | `chromiumoxide` sits in `afr_tools`, the stream source in `afr_supervisor`, and neither reaches `daemon/` |
| `make acceptance` (live, Linux, on demand) | not in a green PR | both prime specs run on a burst machine before the PR opens |
| File & Function Length (file ≤350 lines, function ≤50, method ≤70) | yes | the vendor walk, each vendor, the snapshot and the check each stay one module |

## Prior-Art / Reference Implementations

- OpenCode’s search loop records attempted vendors in memory for one query. In random mode it tries another vendor on HTTP 429. Its hosted Console documents a $0.01 customer charge after a valid result set. Neither source establishes how Console accounts for physical upstream attempts. [Search loop](https://github.com/anomalyco/opencode/blob/2b8f912c8623a79688e236aa94d1e384fac3a325/packages/core/src/websearch.ts#L201-L220) · [Console billing](https://github.com/anomalyco/opencode/blob/2b8f912c8623a79688e236aa94d1e384fac3a325/services/site/src/docs/content/console/websearch.mdx#L36-L40)
- M259 uses the per-query attempted set for fallback. The committed reservation follows the existing decision evaluator: reserve once per physical attempt before calling the vendor. The runtime fee covers the search for the customer. [Decision evaluator](../../../rustd/crates/harness/af_providers/src/decision/mod.rs#L19-L21)
- **Reference:** the decision call reads its vendor key from the platform-admin vault on every call (`af_providers/src/decision/**`; `afd_credential/src/provider/decision.rs`). §1 keeps that inside the daemon, so no runner holds a key.
- **Reference:** `MemoryStore` and `RunMemory` (`afr_tools/src/generic/memory.rs`), a guffbolt trait the runner serves with no credential. §7 gives the browser the same split.
- **Reference:** use the redirect chain for local reads. Browser admission must supply the actual request to the same origin-policy rules.
- **Divergence:** none from the HTTP standard. The CLI keeps its six practices (SPEC-PRIOR).

## Sections (implementation slices)

Build order: §1; then §2 and §4; then §3 and §5; §6's spike before §7; then §8; §9 last.

### §1 — The daemon reserves each vendor dispatch before sending

The runner posts each search or extract once, including on timeout, lost response or 5xx. The daemon validates the input and the live public fleet before dispatch. Search visits each configured vendor at most once in one request, under one deadline inside the runner call timeout. Explicit new tool calls are distinct purchases.

**Deadline.** Use a shared 12-second daemon budget for the complete verb, from handler entry through the final outcome. This fits the existing runner minimum of 13 seconds and default of 20 (`afr_supervisor/src/config/tuning.rs`, `client/http.rs`), and follows the existing 12-second bounded-dispatch precedent. Enforce that inequality in the config test. Divide remaining time at each dispatch among the remaining eligible vendors, including the current vendor. Two eligible vendors give the first at most half the remaining time. The second gets the remainder. Key resolution, reservations and reading bodies consume the same budget. The runner measures one monotonic tool deadline from before the verb POST through any local fallback. Pass the remaining duration into the redirect chain. A lost response ends the call with outcome unknown.

A vendor is skipped while it cools or while the platform-admin vault holds no key bag under its name. Otherwise the daemon makes one call, the key in a header and never in the URL. Search returns validated results on success. A vendor failure can advance the search. Policy, fencing, reservation and overall deadline failures end the walk.

Each vendor module implements one `Vendor` trait in `af_providers/src/web/`. It takes the key per call, holds none, and never retries inside a call, as `DecisionEvaluator` documents (`af_providers/src/decision/mod.rs:21`). Request up to ten results. Track the requested Exa content options when estimating spend. Search and standalone contents have distinct pricing. [Exa pricing](https://exa.ai/pricing)

**Cooldown.** A vendor cools only for a wait it names, parsed by `guffbolt_ai::wire::retry_after` (`guffbolt-ai/src/wire/retry/mod.rs:253`). No named wait means no cooldown. The cooldown lives in a `moka` cache in `afd_fleet` (`afd_fleet/Cargo.toml:77`), read through the daemon's clock seam.

**Extract.** Before vendor dispatch the runner rejects a URL carrying userinfo or changed by the run’s secret masker. The daemon applies its HTTPS, public-fleet and blocked-address checks. Send one URL to Parallel with `advanced_settings.full_content: true`. Accept a successful entry with full content for the single requested page. The vendor’s associated URL alone does not establish the final URL after redirects. Start with its documented dynamic fetch policy and measure freshness on a controlled changing page. [Parallel Extract API](https://docs.parallel.ai/api-reference/extract/extract)

Decode per-URL `errors[]` even on HTTP 200. For a temporary fetch failure (upstream 429 or 5xx), transport failure, vendor outage or cooling, the daemon may return the typed outcome `extract_unavailable` (502/503) with `local_read_permitted: true` only after checking live run ownership, fence and public policy again. The runner may then make one credential-free local GET under its remaining tool deadline and normal per-hop policy. A definitive per-page 4xx other than 429 returns `page_unavailable` with the upstream status. A malformed or ambiguous response, including missing full content, returns `extract_invalid_response`. Neither permits local fallback. A generic 502/503, lost response, denied policy, or reservation failure carries no permission. Expose a bounded reason to the model and omit raw upstream error content.

**State authority.** For each eligible vendor, resolve its platform-admin key, revalidate run ownership, fence and public policy, and increment `thread.run_web_calls` in a committed reservation before dispatch. A refused or failed reservation sends nothing. Release database locks before network I/O. A crash between commit and send can leave one unused reservation. Counts bound physical attempts from above and do not reconcile invoices.

A replacement run can reuse a landed response for the same turn, operation and call via the effect key. The replay row records zero dispatches. A fresh dispatch still needs its own committed reservation. [Reservation and replay](../../../rustd/crates/daemon/afd_fleet/src/run/web/sql)

A database failure or ambiguous commit ends the walk with 503 `web_reservation_unavailable`, zero dispatches under that reservation, and no local-read permission. A stale fence retains its existing refusal. A caller who receives this failure sees an unavailable tool result.

- **Dimension 1.1** — DONE. `a_vendor_call_is_counted_before_it_leaves`: the fake vendor observes its committed reservation and the explicit fast mode. Crash after commit leaves one reservation and zero calls. A failed reservation or stale fence at fallback leaves the next vendor untouched.
  Assert the 503 and its problem code, zero vendor requests, and no fallback after a reservation error.
- **Dimension 1.2** — DONE. a failed vendor falls over → Test `a_failed_vendor_falls_over_to_the_next` (integration): Parallel answers 500, Exa answers 200 → `{vendor:"exa"}`, both counted. Both answer 500 → 502 naming each vendor's status, each upstream called once.
- **Dimension 1.3** — DONE. only a named wait cools → Test `a_cooling_vendor_is_skipped_until_its_named_wait_ends` (integration, the clock seam): Parallel's 429 with `Retry-After: 30` → Exa alone answers next. At 31 seconds Parallel is tried again, and a 429 naming no wait cools nothing. Every vendor cooling → 503 with `Retry-After` and zero calls.
- **Dimension 1.4** — DONE. a vendor without a key is skipped → Test `a_vendor_without_a_vault_key_is_skipped` (integration): only the `exa` bag → Parallel sees no call. No bag at all → 503 with the new code, zero calls and no row.
- **Dimension 1.5** — DONE. a call that may not leave reaches no vendor → Test `a_web_call_that_may_not_leave_reaches_no_vendor` (integration): a `restricted` fleet → 403. A stale fence → the stale-fence code; an extract of `https://169.254.169.254/` or `http://example.org` → 400. Each case makes zero upstream calls and writes no row.
- **Dimension 1.6** — DONE. no key leaves the daemon → Test `no_vendor_key_reaches_a_runner_or_a_log` (integration): a sentinel key per vendor. Each is absent from every verb answer, run payload, error sentence and captured log line, and present only in the upstream's header.
- **Dimension 1.7** — DONE. An extract reads a public page → Test `an_extract_returns_the_pages_markdown` (integration): `{url:"https://example.org/a"}` → the upstream's Markdown. One `parallel`/`extract` row reads 1.
  Exercise per-URL errors inside a 200, a successful full-content result, and a missing full-content field. Before live acceptance, capture sanitized fixtures for a known redirect, an unreachable page and a rate-limited call.
- **Dimension 1.8** — DONE. `a_stalled_vendor_is_dispatched_once_and_answers_inside_the_deadline`: timeout and lost reply exercise the real runner client. Each vendor sees at most one request and the whole walk respects the caller deadline.
  With both vendors eligible test just below and just above the first share. Repeat at the minimum supported runner timeout and verify that one local fallback can spend only the time left.

### §2 — `web_search` is our function tool on every wire; hosted search is deleted

guffbolt gains the `SearchBackend` trait beside `Outbound` (`guffbolt/src/tools/outbound/mod.rs:158`), with `search` and `extract`. `web_search {query}` answers each result as a Markdown heading link, its date and its excerpts, within the tool output budget.

guffbolt-ai loses `Hosted`, `Request.hosted`, `WEB_SEARCH_MESSAGES` and `fn hosted`, so no wire sends a provider tool. The runner's `SearchBackend` is the verb client in `afr_tools`. `WEB_SEARCH` becomes a supervisor entry, and `Runtime::Provider`, `offer::hosted`, `HOSTED_ELSEWHERE` and `HostedToolUnavailable` go.

- **Dimension 2.1** — DONE. no wire sends a provider tool → Test `every_wire_offers_web_search_as_a_function` (unit, guffbolt-ai): each of the five wires offers `web_search` as a function. None sends `web_search_20250305`, `{"type":"web_search"}` or `googleSearch`.
- **Dimension 2.2** — DONE. results read as Markdown → Test `a_web_search_answers_its_results_as_markdown` (unit, guffbolt, a fake backend): two results → two `## [title](url)` blocks with dates and excerpts. A result with no title shows its URL.
- **Dimension 2.3** — DONE. a Chat model searches → Test `a_chat_model_searches_through_the_verb` (integration, `afr_agent`, fake Chat stream and verb): one verb call feeds the next request's tool result. A 403 reads `[network_restricted]` naming "Allow all", and the run continues.

### §3 — `web_fetch` reads a page by the fleet's policy

The runner's backend decides before any call. A host the fleet's policy names, through `allow` or the package registries, is read locally through `get_chain`, which re-admits every hop. Any other host goes to `POST L/extracts` on a public fleet and is refused on a private one, naming `request_access {host}` and "Allow all".

**Why the split.** A vendor fetches from its own servers, so a host that admits only the runner cannot be reached through it. The local path keeps today's refusal of private and metadata addresses (`af_egress/src/resolve/mod.rs:60`).

`MAX_REDIRECTS` (`af_egress/src/redirect/mod.rs:16`) becomes 20, the Fetch standard's limit: "If request's redirect count is 20, then return a network error" (fetch.spec.whatwg.org). `http_request` shares it.

With no `max_chars`, a page stops at the command output budget, 40,000 bytes (`guffbolt/src/tools/process/output.rs:22-24`). The local path parses once with `html2text`'s `parse_html` (`src/lib.rs:3130`), renders Markdown from that tree, and appends each JSON-LD block under its own heading. It refuses a body that is not text.

- **Dimension 3.1** — DONE. `an_allowlisted_page_is_read_locally_through_its_redirects`: test a local 301, 302, 200 chain. A public fleet reads across an unlisted public host if each hop is admitted. A restricted fleet stops before DNS or connection to the unlisted host. Its refusal gives the canonical hostname and names `request_access {host}`. Neither path forwards credentials across origins.
- **Dimension 3.2** — DONE. the Fetch limit holds → Test `the_twenty_first_redirect_is_refused` (unit, `af_egress`): 20 redirects are followed. The 21st stops the chain with its hop-limit reason.
- **Dimension 3.3** — DONE. an unlisted host routes by network → Test `an_unlisted_host_goes_to_extract_only_on_a_public_fleet` (unit, `afr_tools`, a fake verb): public → one extract call. Private → `[network_restricted]` naming `request_access`, with no extract and no local request.
- **Dimension 3.4** — DONE. a page keeps its structured data → Test `a_fetched_page_comes_back_as_markdown_with_its_json_ld` (unit, guffbolt): an `<h2>`, a `<ul>`, a link and one `application/ld+json` block. The answer holds `## `, `* `, `[text][1]` and the JSON-LD once; a plain `<script>` stays dropped.
- **Dimension 3.5** — DONE. the default budget holds → Test `a_fetch_without_max_chars_stops_at_the_output_budget` (unit, guffbolt): a 50,000-character page → 40,000 characters. A closing line names the total.
- **Dimension 3.6** — DONE. a binary body is named → Test `a_binary_body_is_refused_with_its_type` (unit, guffbolt): `application/pdf` on the local path → `[unsupported_media] application/pdf`, with no body bytes.
- **Dimension 3.7** — DONE. `an_extract_outage_falls_back_to_a_local_read`: one eligible public read on a typed and authorized vendor failure. Losing public access, a blocked destination or an expired deadline yields zero fallback connections. A bare gateway 503 and an extract 200 containing a permanent per-page refusal make zero local requests.

### §4 — `request_access` asks for a host

Add `{host}` alongside the existing `{name, scope?}` shape. Validate a bare DNS hostname and canonicalize it to ASCII. Refuse address literals, localhost, single-label names, and URLs with scheme, userinfo, port or path. For a refused redirect the runner binds `evidence: {tool: "web_fetch", from_host, to_host}` to the actual tool call and run. Use only the ASCII hostnames of the redirecting and refused origins. The daemon requires the known tool enum, validates both bare hostnames, checks `to_host == host` and rejects unknown fields. Direct host requests omit redirect evidence. The model supplies only the requested host.

Key grants by `(fleet_id, grant_type, service)`. Include kind in upsert, lookup, decision, revocation, policy build and every credential-only consumer, including the GitHub publisher. Existing secret and integration grants retain their behavior. The card names the host, refused tool and source of the redirect from recorded evidence. Scope the card to the fleet’s web access. Command reach also depends on the assigned runner network policy. Label the advisory decision date “Respond by”. The gate can still be answered after that date.

The grant and gate resolve together. The run whose turn raised the card receives a continuation carrying outcome, host and refused tool. Approval directs the model to retry the original read under fresh policy. Denial directs it to explain the refusal. A concurrent run finding an existing card continues with pending status and receives no continuation for that card. Revocation affects policies built afterwards. Restricted fleets keep search and extraction disabled.

Example dashboard card after a restricted fleet follows a migration guide link:

> **Allow release-assistant to reach support.vendor.example?**
>
> While reading the migration guide, `web_fetch` received a redirect from `docs.vendor.example` to `support.vendor.example`.
>
> This read needs access to `support.vendor.example`. Approving adds this host to the fleet’s web access for future runs until you revoke it. Credentials require a separate grant.
>
> **Approve** · **Deny**

Approve or Deny resumes the turn that asked. The model chooses whether to call `web_fetch` again. The dashboard can show the recorded decision independently of whether another fetch succeeds.

- **Dimension 4.1** — DONE. a host request raises one card → Test `a_host_request_raises_one_card_and_waits` (integration): `{host:"www.booking.com"}` → a `pending` `host` grant and one card. The turn settles waiting.
- **Dimension 4.2** — DONE. an approved host opens no search → Test `an_approved_host_joins_the_allowlist_and_opens_no_search` (integration): Approve → the resumed run's `allow` holds the host. `POST L/searches` still answers 403.
- **Dimension 4.3** — DONE. an address is refused → Test `a_host_request_for_an_address_is_refused` (integration): `10.0.0.5`, `localhost` and `169.254.169.254` → the refusal, no row and no card.
- **Dimension 4.4** — DONE. one kind per request → Test `a_request_naming_both_a_name_and_a_host_is_refused` (unit, `afr_tools`): both, or neither → `invalid_arguments`, and nothing is posted.
- **Dimension 4.5** — DONE. a person sees the host → Test `an access card for a host names it` (unit, vitest, `ui/packages/app/components/domain/approvals/FleetApprovalSummary.test.tsx`): the card names the ASCII host, originating host, refused tool, grant reach and lifetime. “Respond by” labels the advisory date. Deny leaves “Can access” unchanged. Feed a redirect with a signed path and query. Verify both are absent from the grant, gate, exact-action view and continuation.
- **Dimension 4.6** — DONE. The CLI lists it → Test `grant list shows a host grant` (unit, handler, `cli/test/`): a `host` grant renders its kind and host. `--json` carries `kind: "host"`.
- **Dimension 4.7** — DONE. `a_host_and_a_credential_of_one_name_stay_two_grants`: approval and revocation apply independently and a host grant cannot authorize publication.
  Assert that host-only grants cannot deliver a vault secret, appear in its holders list, produce a credential receipt, or select a credential on the card.
- **Dimension 4.8** — DONE. preserve raised, already pending and already granted as distinct wire outcomes. Race two requests: one card, and the losing run cannot infer approval from an absent card id. Repeat after an actual approval and verify the covered outcome.

### §5 — Sources reach the thread

Create the sanitized sources once and carry the same list in the live `ToolCallCompleted` frame, the saved `af_wire::tool_trace::ToolTraceCall` and the completed call in `thread.items`. On reload the dashboard reads `readSavedTrace(bodies.tool_calls)` in `fleet-stream-row.ts`. Item history and live activity must apply the same visibility rules. Older calls and refusals default to no sources. Measure each serialized envelope against `af_wire::protocol::MESSAGE_BYTES_MAX`, as `afr_agent/src/records/mod.rs` does for a posted call record. Respect the remaining space in the completion frame, call record and saved report. Keep the ordered prefix that fits both. Never truncate a URL into a different link.

Apply the run’s secret masking and URL disclosure rules before serialization, including to browser snapshots and titles. For vendor extraction cite the safely displayable requested URL unless a final destination is independently established and permitted. Keep signed redirect paths and queries masked on every surface.

- **Dimension 5.1** — DONE. a search carries its sources → Test `a_completed_search_carries_its_sources` (unit, `afr_agent`): two results → both URLs and titles, in order. A `[network_restricted]` answer carries none.
- **Dimension 5.2** — DONE. a hostile URL is not a link → Test `the run summary links only web sources` (unit, vitest, `ui/packages/app/components/domain/conversation/summary/recorded-run-resources.test.tsx`): two sources → two links with `rel="noopener noreferrer"`. `javascript:alert(1)` → text with no `href`.
- **Dimension 5.3** — DONE. `a_redirected_fetch_keeps_its_source_after_a_reload` and `a_browser_click_keeps_its_source_after_a_reload` passed on PostgreSQL and NATS. The compact turn and expanded item return the same safe sources. The runner ledger case checks redaction and the source lists in live and saved history. [Integration cases](../../../rustd/crates/e2e/af_e2e/tests/integration_tool_trace/sources.rs) · [Runner ledger cases](../../../rustd/crates/runner/afr_agent/src/ledger/source_tests.rs)
  Reload from persisted turn JSON with the live stream disconnected. Compare all three representations, including an old trace without sources and a list near the frame limit.

### §6 — Spike: Chromium in the run's VM, driven from the supervisor

After M258 merges, run the spike on our Firecracker guest before building browser actions. Record the kernel, guest image and client revisions with the seven observations.

1. Firecracker supplies the isolation boundary. The inner environment runs tenant processes as user and group 1000, with mount and interprocess communication namespaces. M258 removed the Landlock, seccomp, `no_new_privs` and capability checks from the guest launch path. The pinned kernel overlay sets `# CONFIG_USER_NS is not set`. Verify the booted guest configuration and whether Chromium can use user namespaces from the tenant process. Record the effective renderer sandbox from a real launch. Indy decides which browser sandbox configuration can ship. [Guest launch](../../../rustd/crates/guest/afg_entry/src/confine/inner/enter.rs) · [Kernel overlay](../../../scripts/toolbox/guest.config)
2. Build a baseline and a headless shell candidate with the merged toolbox pipeline. The pinned Debian snapshot feeds mmdebstrap. The builder packs an LZ4HC-compressed Enhanced Read-Only File System (EROFS) image and the candidate action inventories and scans it. Record both sizes against the original 159,999,999-byte limit and the approved 425,000,000-byte limit. Record both image digests, installed dependencies, package and inventory counts, reproducibility, startup smoke tests and scan verdicts. [Toolbox builder](../../../scripts/toolbox/build.sh) · [Candidate action](../../../.github/actions/build-toolbox/action.yml)
3. `chromiumoxide` 0.9.1 against the pinned build: connect, navigate, `Accessibility.getFullAXTree`, click by `backendDOMNodeId`, `Page.captureScreenshot`. Record every deserialize failure, and which request kinds pause at the `Fetch` stage.
4. Prove a lossless bidirectional CDP transport, including an intact 5 MiB screenshot. `afr_engine_firecracker` dials the microVM over vsock. `afr_guest_client` speaks `af_guest_wire` to `afg_agent`, served by `agentsfleet-guest` from the `afg_entry` package. Probe non-terminal process I/O and a separate vsock stream before choosing the browser transport. Compare payload digests at both ends across a checkpoint freeze. [Vsock route](../../../rustd/crates/runner/afr_engine_firecracker/src/vsock.rs) · [Guest client](../../../rustd/crates/runner/afr_guest_client/src/api/mod.rs)
5. The snapshot's size on three real pages, against the tool output budget.
6. Memory after one page and after ten, and the time from start to the first snapshot, cold and warm.
7. Hold a browser open across a checkpoint, restore, and prove the disposition of old references and profile data. Verify the profile is outside the persisted workspace and that a restart clears it. `/run` is a guest-owned mode `0755` mount and tenants cannot write there. `/dev/shm` is a tmpfs sized at one quarter of the run's memory grant. [Guest mounts](../../architecture/runner_execution.md#sandbox-filesystem)
  Distinguish a boundary save while Chromium is open from final capture and restore preparation. Close and reap the browser process tree before final capture or restore. Record the real final-capture outcome and verify that restored references issue zero input events.

Repeat §8 under `allow_all`, `deny_all_egress` and `allow_list_egress`. For restricted fleets offer browser actions only where the effective engine policy proves enforcement of fleet destinations even when interception is unavailable. Withhold the browser when that proof is absent. Check name resolution and the browser’s real memory grant on the merged guest.
Record `Browser.getVersion`, the ten-page memory measurement against the actual VM grant, transport integrity and save/restore results. Before shipping actions also pass §8’s origin-policy trial and §9.2 on Firecracker.

- **Dimension 6.1** — DONE. Discovery records checks 1 to 7 and the packaged renderer trial. Indy approved the tested sandbox configuration on Dec 1. [Discovery](#discovery-consult-log)

### §7 — The browser is our tool: typed verbs over a snapshot with references

guffbolt gains `Backend::Browser` and `with_browser`, as memory has `Backend::Memory` and `with_memory` (`guffbolt/src/tools/builder/catalog.rs:48-53`). A `Browser` trait in `tools/browser.rs` serves three tools with typed, `deny_unknown_fields` arguments. `Env::browser()` and `NO_BROWSER` (`guffbolt/src/tools/env/mod.rs:55,260,333`) go.

One run owns a lazily started browser, shared with its children and serialized by a mutex. The supervisor supplies the transport proved by §6 and launches Chromium with the sandbox configuration Indy approves. Use an ephemeral profile outside the checkpoint and prove its lifetime.

The three tools remain sandbox tools. A snapshot names the safely displayable committed URL, title, nodes and opaque actionable references. Bind references to the browser generation and snapshot. After navigation, reconnect or restore, an old reference returns `stale_ref` even when node numbers repeat.

`screenshot` takes the `image` tool's gate. It is refused before the capture on a wire with no image input, then fitted to 2048 pixels and 5 MiB (`guffbolt/src/tools/limits.rs:41-45`). `fitted` (`files/image.rs:258`) becomes a shared helper. M259_001 supplies the usable BrowserSource and runtime check. M259_002 owns prompt text and should withhold both screenshot and image when the wire cannot accept images. M259_001 extends the request_access description just enough to name hosts. M259_002 owns the subsequent wording pass.

M258 provides guest-agent process spawn and kill, memory accounting and the Firecracker egress boundary. Choose the browser byte route from §6 evidence on the merged revision.

- **Dimension 7.1** — DONE. `a_malformed_browser_action_is_refused_naming_the_field` passed. An unknown action and a click without a target each return `invalid_arguments` naming the offending input. Neither reaches the browser.
- **Dimension 7.2** — DONE. `a_click_on_a_reference_answers_the_fresh_snapshot` checks the opened URL and title, and distinct references for a link and a button.
- **Dimension 7.3** — DONE. The click test verifies the exact DevTools node and the destination snapshot. `a_new_browser_refuses_a_reference_from_its_predecessor` reuses a node number in a fresh session and checks `stale_ref` with zero input commands. The Firecracker restore exercise observed zero input from the previous session. [Session cases](../../../rustd/crates/runner/afr_supervisor/src/browser/session/tests/mod.rs) · [Discovery](#discovery-consult-log)
- **Dimension 7.4** — DONE. `a_screenshot_takes_the_image_gate` passed. A 4,000-pixel-wide capture returns a PNG 2,048 pixels wide. The text-only wire returns `image_input_unavailable` before capture.
- **Dimension 7.5** — DONE. `a_browser_that_cannot_answer_says_why` checks the refusal when the sandbox engine supplies no browser. `a_page_lost_mid_load_says_that_it_closed` checks the DevTools connection loss during navigation.

### §8 — Every browser request meets the fleet's policy twice

The engine's egress wall (M258) is the boundary. Intercepting requests over CDP misses WebRTC and Domain Name System (DNS) traffic, and may miss WebSocket and worker requests. The check below is the second line, and the source of our refusal texts.

Use CDP request interception before navigation on each target. Apply shared egress admission to the actual URL, method and policy-relevant body of each paused request. If required input is unavailable, refuse the request. Apply resolution and blocked-address checks and continue only admitted requests.

**Dimension 8.4** — DONE. `a_browser_form_post_is_judged_by_its_method_and_body` passed. The policy distinguishes a GET and a form POST at the same URL and tests both values of a JSON field. The Firecracker trials recorded zero refused requests at the origin and blocked unlisted traffic after the DevTools session dropped.

- **Dimension 8.1** — DONE. `the_browser_refuses_a_private_address` passed. A private name, the literal metadata address and a name resolving to that address each return `blocked_address`.
- **Dimension 8.2** — DONE. `the_browser_refuses_a_host_a_private_fleet_lacks` passed. The allowlisted host resolves without minting a header, and the other host receives `host_not_allowed`.
- **Dimension 8.3** — DONE. The three Firecracker policy trials covered WebSocket and WebRTC traffic, including unlisted and private destinations. `only_the_public_assignment_and_public_fleet_have_a_browser` passed for the restricted fleet on a public assignment. [Discovery](#discovery-consult-log)

### §9 — The real path, end to end

- **Dimension 9.1** — DONE. `prime-curious-otter.spec.ts` passed on `96ce588de` in 23.552 seconds. The public fleet searched, read the requested result and cited it, and its citations and Sources survived a dashboard reload. The answering run reserved one `search` and one `extract`. On the preceding `3590ddf49` run, the model answered after searching and skipped the requested page read. The updated tool guidance asks the model to read a result when the person asks it to open the page. [Latest hosted evidence](https://github.com/agentsfleet/agentsfleet/actions/runs/46129180070/artifacts/15257104912)
- **Dimension 9.2** — DONE. `prime-research-chat.spec.ts:242` (consolidated from `prime-nosy-magpie.spec.ts` in `M269_001`) passed live on `https://api-dev.agentsfleet.net` / `https://app-dev.agentsfleet.net` across deploys `49158181748`, `49164965831`, and `49177036080` (`browser_open` → `browser click` by reference → `screenshot` → destination title & source verified).
- **Dimension 9.3** — DONE. `approving_a_redirected_host_finishes_the_original_read` (af_e2e): a scripted model follows the retry instruction: zero contacts before Approve, one after the resumed fetch, and the final answer contains the page sentinel. A second script declines to retry: the continuation arrives, the destination sees zero requests, and the UI never reports a successful read.
- **Dimension 9.4** — DONE. `denying_a_redirected_host_contacts_neither_it_nor_a_vendor` (af_e2e): zero destination DNS lookups, connections, vendor requests and reservations. The grant is revoked and the resumed agent explains the denial.

### §10 — Fleet chat shows when recent changes cannot be saved

The dashboard reads the merged activity types in `afd_api_wire`. The live stream announces recorded activity with `catching_up`. The fleet chat's message history includes `request_json`, which holds the save event. The header-only turns list omits that field. [Activity writer](../../../rustd/crates/daemon/afd_turns/src/view/activity.rs) · [History projection](../../../rustd/crates/daemon/afd_turns/src/view/history/statement/select_thread_page.sql)

The daemon emits `save_refused_for_size` once at the start of a refusal streak with `scope` (`turn`, `task_base` or `task_increment`), `new_bytes`, `ceiling_bytes`, `durable_task_id` for task scopes and `first_refused_at`. It emits `save_resumed` when saving succeeds again with the scope and, for a task, `durable_task_id`. The ceilings are 16 GiB per turn save, 16 GiB per task base save and 1 GiB per task increment. The dashboard displays the event's sizes in human-readable units and the daemon decides eligibility. [Activity payloads](../../../rustd/crates/daemon/afd_api_wire/src/activity/mod.rs) · [Ceilings](../../../rustd/crates/daemon/afd_fleet/src/run/save_ceilings.rs)

Show the warning inline in the affected fleet chat. For a turn save, use this copy:

> This fleet's latest changes (<new_bytes, human-readable>) are larger than one save can hold (<ceiling_bytes>). It keeps working, but these changes won't survive a host failure until they shrink.

For either task scope, name the affected task in the warning using its name already present in the chat or its `durable_task_id`. On `save_resumed` for the same scope and task, show a quiet “Saving again” and collapse the warning and recovery into one entry. Other open streaks keep their warnings. Use the same chat history projection for the existing live catch-up read and for reload. No new route, polling or second fetch.

The events carry a durable task ID. The dashboard displays an available task title from the existing Work panel read and falls back to the ID. The initial chat history reads the latest 20 rows. An older still-open streak needs its refusal in the served rows or a projection of the open streak. [Chat history read](<../../../ui/packages/app/app/(dashboard)/w/[workspaceId]/fleets/[id]/components/view-data.ts>)

- **Dimension 10.1** — DONE. Component tests `shows the fleet or task whose latest changes exceed one save` and `collapses only the matching warning when saving resumes` cover the three scopes, copy, both event sizes, replay and recovery of one streak while other warnings stay active. Tests also cover the existing task title, ID fallback and malformed activity. [Component tests](../../../ui/packages/app/components/domain/conversation/thread/FleetSaveNotices.test.tsx)
- **Dimension 10.2** — DONE. `fleet chat restores the save warning and its recovery without another request` passed in desktop and mobile Chromium. The fixture sends the daemon's `catching_up` signal and serves each receipt from message history. Live delivery takes one history read each time. The initial load and both reloads each take one history read, and their other requests match the chat without save activity. The Playwright run attaches `save-warning.png` and `saving-again.png` for both projects. [Browser test](../../../ui/packages/app/tests/e2e/fleet-chat-save-notices.spec.ts)

## Interfaces

**Tools.**

```
web_search {query}                  "## [title](url)", date, excerpts; refusal [network_restricted] <sentence>
web_fetch  {url, max_chars?}        Markdown, then each JSON-LD block; max_chars defaults to the output budget
request_access {name, scope?} | {host}
browser_open {url}                  the snapshot: title, URL, a line per node, a reference per actionable node
browser {action:"read", find?}      the snapshot again; with find, only nodes whose text matches
        {action:"click", target} · {action:"type", target, text, submit?}     target: a reference such as e7
        {action:"scroll", direction:"up"|"down"} · {action:"back"}
screenshot {}                       a PNG through the image gate
refusals  [browser_unavailable] · [stale_ref] · [host_not_allowed] · [image_input_unavailable]
```

**Run verbs.** Search and extract use the fence and call number. Each sends once. Access keeps its single-send client and reports the typed decision state.

```
POST L/searches {fencing_token, call_number, query}  200 {vendor, results: [{url, title?, published?, excerpts[]}]}
POST L/extracts {fencing_token, call_number, url}    200 {vendor, url, title?, content}   content is Markdown
POST L/access   {fencing_token, name, scope?} | {fencing_token, host, evidence?: {tool:"web_fetch", from_host, to_host}}   grant_id, state: raised|pending|covered, gate_id?
```

**Codes.** The merged registry and problem table agree on `UZ-WEB-001` through `UZ-WEB-010`. The browser tool refusals above use tool-result tags. Stale fences keep the existing refusal. [Web codes](../../../rustd/crates/foundation/af_core/src/error_code/web.rs) · [Registry](../../../rustd/crates/foundation/af_core/src/error_code/mod.rs) · [Problems](../../../rustd/crates/foundation/af_core/src/problem/web.rs)

```
403  a private fleet's web call                 503  no vendor key is configured
503  every vendor is cooling, with Retry-After   502  every vendor failed, naming each status
400  an extract URL or a host request names an address
503  web_reservation_unavailable (walk ends)     502  page_unavailable or extract_invalid_response
502/503  extract_unavailable (local_read_permitted explicitly authorized for this call)
```

**Runner wire.** The v6 baseline moved to v7 in M259 and v8 in M258. v8 retains `ToolCallCompleted.sources`, `ToolTraceCall.sources`, and name-or-host access requests. Search and extract use the fenced call number. M258 adds replacement-run effect replay and the Firecracker and checkpoint shapes. [Protocol version](../../../rustd/crates/protocol/af_wire/src/protocol/mod.rs) · [Web verbs](../../../rustd/crates/protocol/af_wire/src/web/mod.rs)

**Schema.** `thread.run_web_calls` keeps its registered migration and keys rows by `run_id`, `call_number`, `vendor` and `operation`. M258 adds `effect_key` and the reusable `response`, and allows zero dispatches for a replay. Counts follow run retention through the cascading foreign key. Grant uniqueness includes fleet, kind and service. Completed tool calls retain nullable `sources` alongside M258's `effect_key` and `answer`. [Web-call table](../../../rustd/crates/daemon/afd_db/schema/20261127164600_thread_run_web_calls.sql) · [Migration registration](../../../rustd/crates/daemon/afd_db/src/migration.rs) · [Thread items](../../../rustd/crates/daemon/afd_db/schema/20261108125110_thread_items.sql)

## Failure Modes

| Mode | Kind | Cause | Handling (response and what the caller observes) | Test |
|------|------|-------|--------------------------------------------------|------|
| A private fleet searches | security | the model calls `web_search` on a `restricted` fleet | the runner refuses first, the daemon again; zero vendor calls | `a_web_call_that_may_not_leave_reaches_no_vendor` |
| Server-side request forgery (SSRF) by extract | security | a URL names a metadata or private literal | 400 before any call | `a_web_call_that_may_not_leave_reaches_no_vendor` |
| Key leak | security | a key rides a payload, a sentence or a log | no key leaves the daemon | `no_vendor_key_reaches_a_runner_or_a_log` |
| Redirect out of policy | security | a restricted fleet’s allowlisted host redirects to an unlisted one | `host_not_allowed`; the second host gets nothing | `an_allowlisted_page_is_read_locally_through_its_redirects` |
| Vendor down or rate-limited | failure | a 5xx or 429 | the next vendor answers; 502 only when all fail | `a_failed_vendor_falls_over_to_the_next` |
| Every vendor cooling | capacity | each named a wait | 503 with `Retry-After`; no call | `a_cooling_vendor_is_skipped_until_its_named_wait_ends` |
| No vendor configured | failure | no key bag in the platform-admin vault | 503 with its code; no call | `a_vendor_without_a_vault_key_is_skipped` |
| Lost reply | failure | the runner cannot tell whether a call left | return the unknown outcome within the deadline and do not redispatch | Dimension 1.8 |
| Stale run | failure | a superseded fence posts | the stale-fence code; no call | `a_web_call_that_may_not_leave_reaches_no_vendor` |
| Hostile source | security | a result's URL is `javascript:` | shown as text, never linked | `the run summary links only web sources` |
| Unreadable body | failure | a PDF on the local path | `[unsupported_media]` naming its type | `a_binary_body_is_refused_with_its_type` |
| Browser reaches a private address | security | a page sends Chromium to `10.0.0.5` or the metadata address | failed by the check; stopped by the engine's wall | `the_browser_refuses_a_private_address` |
| A request kind the check never sees | security | WebRTC, DNS, a WebSocket or a worker | the engine's wall stops it | `a_browser_request_the_check_misses_meets_the_engines_wall` |
| Lost CDP session | failure | the stream into the VM drops | requests stay paused; `[browser_unavailable] the page closed` | `a_browser_that_cannot_answer_says_why` |
| Stale reference | failure | the page changed since the snapshot | `[stale_ref]`; no click sent | `a_click_on_a_reference_answers_the_fresh_snapshot` |
| Malformed action | failure | an unknown or partial action | `invalid_arguments` naming the field | `a_malformed_browser_action_is_refused_naming_the_field` |

## Invariants

1. No vendor key leaves the daemon — only §1's handler reads a key bag, per call; no wire type has a field for one (Dimension 1.6).
2. A private fleet sends a vendor nothing — the daemon reads `http_egress` from the fleet row before the vendor walk (Dimension 1.5).
3. Every vendor dispatch has a committed reservation. A crash before dispatch can leave a reservation unused (Dimension 1.1).
4. No wire sends a provider-hosted tool — `Hosted` is deleted, so no code can name one (Dimension 2.1).
5. Local requests share the egress policy — `web_fetch`, `http_request` and the browser check all call `Egressed` (Dimensions 3.1, 8.2).
6. End the browser process tree and confirm exit before run-end capture. Prove intermediate save, final capture, restore and stale references separately (§6 and Dimension 7.3).

## Metrics & Observability

| Metric / event | Audience | Fires when | Properties allowed | Privacy guard | Test |
|----------------|----------|------------|--------------------|---------------|------|
| `web_call` (log) | operator | a vendor call returns | `run_id`, `fleet_id`, `vendor`, `operation`, `outcome`, `ms`, `vendor_status` | no query, no URL, no key | `a_vendor_call_is_counted_before_it_leaves` |
| `agentsfleet_web_calls_total{vendor,operation,outcome}` | operator | the same | vendor, operation, outcome | labels only | `a_failed_vendor_falls_over_to_the_next` |
| `web_vendor_cooling` (log) | operator | a vendor names a wait | `vendor`, `wait_ms` | no key | `a_cooling_vendor_is_skipped_until_its_named_wait_ends` |
| `fleet_access_changed` | product | a host grant is requested, approved, denied or revoked | `fleet_id`, `kind` (`host`), `change` | no host name | `a_host_request_raises_one_card_and_waits` |
| `browser_request_refused` (log) | operator | the check fails a request | `run_id`, `fleet_id`, `reason`, `host` | no path, query, header or body | `the_browser_refuses_a_host_a_private_fleet_lacks` |

## Acceptance Rubric (single scoring surface)

| # | Criterion (observable outcome) | Verify (copy-paste) | Expected | Priority | Graded (VERIFY) |
|---|--------------------------------|---------------------|----------|----------|-----------------|
| R1 | A search answers through the first working vendor, and each dispatch has a committed reservation (§1) | `make test-integration` | exit 0; `a_vendor_call_is_counted_before_it_leaves ... ok`, `a_failed_vendor_falls_over_to_the_next ... ok`, `a_cooling_vendor_is_skipped_until_its_named_wait_ends ... ok` | P0 | ✅ `1,781 passed + 3 exclusive` (`orly gate pr`, `07f1f1f7e9`) |
| R2 | A private fleet sends nothing, and no key leaves the daemon (§1) | `make test-integration` | exit 0; `a_web_call_that_may_not_leave_reaches_no_vendor ... ok`, `no_vendor_key_reaches_a_runner_or_a_log ... ok` | P0 | ✅ `1,781 passed + 3 exclusive` (`orly gate pr`, `07f1f1f7e9`) |
| R3 | Every wire offers our `web_search` and no provider tool (§2) | `make test-unit` | exit 0; `every_wire_offers_web_search_as_a_function ... ok` | P0 | ✅ `2,807 runner + 3,572 daemon + 267 libs` (`orly gate pr`, `07f1f1f7e9`) |
| R4 | No hosted-search code is left (§2) | `git grep -n -w -e WEB_SEARCH_MESSAGES -e HOSTED_ELSEWHERE -e HostedToolUnavailable -e hosted_tool_unavailable -e web_search_20250305 -- rustd` | 0 matches | P0 | ✅ `0 matches` on `main` (`06554060d3`) |
| R5 | `web_fetch` routes by policy, follows 20 redirects and keeps JSON-LD (§3) | `make test-unit` | exit 0; `an_unlisted_host_goes_to_extract_only_on_a_public_fleet ... ok`, `the_twenty_first_redirect_is_refused ... ok`, `a_fetched_page_comes_back_as_markdown_with_its_json_ld ... ok` | P0 | ✅ `2,807 runner + 3,572 daemon + 267 libs` (`orly gate pr`, `07f1f1f7e9`) |
| R6 | A fleet asks for a host and a person approves it once (§4) | `make test-integration` | exit 0; `a_host_request_raises_one_card_and_waits ... ok`, `an_approved_host_joins_the_allowlist_and_opens_no_search ... ok`, `a_host_request_for_an_address_is_refused ... ok` | P0 | ✅ `1,781 passed + 3 exclusive` (`orly gate pr`, `07f1f1f7e9`) |
| R7 | Sources show, and a hostile URL is not a link (§5) | `make test-unit` | exit 0; `a_completed_search_carries_its_sources ... ok`; `the run summary links only web sources` passed | P1 | ✅ Rust + `app` `3,938` unit tests passed (`orly gate pr`, `07f1f1f7e9`) |
| R8 | The spike is recorded before the browser build (§6) | `git grep -n -e "Dimension 6\.1\*\* — DONE" -- docs/v2` | one line | P0 | ✅ `M259_001:304` (`Dimension 6.1** — DONE`) |
| R9 | The browser acts on references, takes the image gate and refuses what the policy refuses (§7, §8) | `make test-unit` | exit 0; `a_click_on_a_reference_answers_the_fresh_snapshot ... ok`, `a_screenshot_takes_the_image_gate ... ok`, `the_browser_refuses_a_private_address ... ok`, `the_browser_refuses_a_host_a_private_fleet_lacks ... ok` | P0 | ✅ `2,807 runner + 3,572 daemon + 267 libs` (`orly gate pr`, `07f1f1f7e9`) |
| R10 | No browser refusal text is left (§7) | `git grep -n -w -e WAITS_FOR_FIRECRACKER -e NO_BROWSER -e test_browser_tools_refuse_until_firecracker -- rustd` | 0 matches | P1 | ✅ `0 matches` on `main` (`06554060d3`) |
| R11 | The live paths work (§9) | `make acceptance SUITE=all` | exit 0; `prime-curious-otter.spec.ts` and `prime-nosy-magpie.spec.ts` passed | P1 | ❌ PARTIAL — `prime-research-chat.spec.ts` (`7/7`, consolidating `curious-otter` `:187` and `nosy-magpie` `:242`) passed live on `dev` (`49158181748`, `49164965831`, `49177036080`); full `SUITE=all` fails solely on unrelated `prime-live-connectors:92` (`af_secrets` Slack masking) and `prime-release-scout:206` (trace truncation) |
| R12 | The asking turn resumes and its scripted retry reads only after approval (§9.3–4) | `make test-integration` | both af_e2e redirect grant cases pass | P0 | ✅ `1,781 passed + 3 exclusive` (`orly gate pr`, `07f1f1f7e9`) |
| R13 | Host and credential grants keep separate authority, dispatch is bounded, and reloaded sources preserve redirect privacy (§1, §4, §5) | `make test-integration` | Dimensions 1.8, 4.7–8 and 5.3 pass | P0 | ✅ `1,781 passed + 3 exclusive` (`orly gate pr`, `07f1f1f7e9`) |
| R14 | Save refusal and recovery render from the existing fleet chat feed and survive reload (§10) | `(cd ui/packages/app && bun run typecheck)`, `make test-unit-app`, `make dry-app` | Typecheck and coverage pass, both component tests and the fake-stream browser test pass, and both screenshots are attached | P1 | ✅ `tsrs --noEmit` + `test-unit-app` + Continuous Integration (`CI`) `dry-app` passed (`151230898097`, `151266905920`) |
| S1 | Lint | `make lint-all` | exit 0 | P0 | ✅ passed (`orly gate pr`, PR Session Notes) |
| S2 | Unit | `make test-unit` | exit 0 | P0 | ✅ passed (`orly gate pr`, PR Session Notes) |
| S3 | Integration | `make test-integration` | exit 0 | P0 | ✅ passed (`orly gate pr`, PR Session Notes) |
| S4 | Version | `make check-version` | exit 0 | P0 | ✅ `all versions match 0.110.0` (`orly gate pr`) |
| S5 | No secrets | `gitleaks detect --redact --no-banner` | exit 0 | P0 | ✅ `no leaks found` (`orly gate pr` + CI `gitleaks`) |

### Behaviour evals

- **Grounding rule:** an answer names only URLs that the run's `web_search`, `web_fetch` or browser returned.
- **Golden set:** the follow-ups in `curious-otter.json` and `nosy-magpie.json`, including the worst known case: booking.com asked of a private fleet. Each failure found in use becomes a follow-up.
- **Ship threshold:** grounding holds in every case, checked by R11, whose specs compare the answer's URLs with the turn's sources.
- **Fallback:** a fleet that cannot search says so and names "Allow all". A fabricated URL fails R11.

## Dead Code Sweep

| Deleted file or symbol | Verify | Expected |
|------------------------|--------|----------|
| the hosted wire specs | `git grep -n -w -e WEB_SEARCH_MESSAGES -e web_search_20250305 -e provider_tools -- rustd` | no output |
| the hosted type and its plumbing | `git grep -n -w -e Hosted -e HOSTED_ELSEWHERE -e HostedToolUnavailable -e hosted_tool_unavailable -e HOSTED_REFUSAL -- rustd/guffbolt rustd/guffbolt-ai rustd/crates/runner rustd/crates/e2e` | no output |
| the provider runtime | `git grep -n -e "Runtime::Provider" -- rustd` | no output |
| the browser refusal | `git grep -n -w -e WAITS_FOR_FIRECRACKER -e NO_BROWSER -e test_browser_tools_refuse_until_firecracker -- rustd` | no output |

**Original author’s symbol inventory. Recheck on merged main.** Production: `guffbolt-ai/src/{lib.rs:47,types/mod.rs:10,types/model.rs:21,26,48,wire/request/mod.rs:12,29,79,84-91}`, `guffbolt/src/lib.rs:111`, `afr_agent/src/{loop/mod.rs:22,214,offer/mod.rs:11,55,65-66,router/mod.rs:23,119,172}`, `afr_tools/src/{catalog/mod.rs:64,315,runtime/mod.rs:66,128,152,stub/mod.rs:49,generic/env/mod.rs:48-49,304,generic/env/lazy.rs:12,95}`, `guffbolt/src/tools/env/mod.rs:55,334`, `guffbolt/examples/fireworks_live.rs:27,197`.

Tests: `guffbolt-ai/src/wire/request/tests.rs:8,79,243-254`, `guffbolt-ai/src/wire/route/tests/counting/unsupported.rs:13`, `afr_agent/src/{offer/tests.rs:13,48,142-143,router/tests.rs:173,222-233}`, `afr_agent/tests/providers/main.rs:51,202`, `afr_tools/src/{catalog/tests.rs:247,338,runtime/tests.rs:10-11,generic/env/tests.rs:17,135,sandbox/browser/tests.rs:40,85}`, `guffbolt/tests/public_api/{plain/answers.rs:135,seam.rs:87}`, `af_e2e/tests/support/definition_run.rs:237`.

Same spelling, other meaning, kept: `afd_http/src/openapi/mod.rs` ("Hosted schedules"); the engine's own Firecracker mentions, which M258 owns (`rustd/Cargo.toml:996`, `afd_runner/src/reconcile.rs:11,110`, `runner/main/src/main_tests.rs:120`, `scripts/test-runner-startup.sh:219`, `docs/architecture/runner_execution.md:312`).

## Out of Scope

- M258 owns the compute engine and its network wall. M259 owns the Firecracker browser spike and the changes it proves necessary.
- The prompt's tool, speaker and environment text, the two approved tool fixes, and images in a message: M259_002.
- A per-fleet or per-workspace vendor choice, and search on a private fleet: ruled out.
- Browser cookies across runs, solving a CAPTCHA, and a forward proxy: not planned.
- Tabs, key presses, select, hover, drag, upload, script evaluation and console logs in the browser: not planned until a fleet needs one.

---

## Product Clarity (authoring record)

1. **Successful user moment** — a person turns on "Allow all" and asks a fleet on any model to compare hotels. The answer lists its sources, and the fleet can open a page and click.
2. **Preserved user behaviour** — `http_request`, approved hosts, the access card and every model's chat keep working. `web_fetch` of an allowlisted host still runs locally.
3. **Optimal-way check** — one search tool, a fixed vendor walk, one count table, and Chromium in the VM the run already has. The gap was hosted search on 8 of 21 models, and no browser.
4. **Rebuild-vs-iterate** — rebuild how search reaches a model and how the browser is reached; iterate on `web_fetch` and `request_access`.
5. **What we build** — two daemon verbs over a vendor walk with a per-vendor count, `SearchBackend`, `web_search` and a routed `web_fetch`. Also a host grant, sources, and three typed browser tools with a request check.
6. **What we do NOT build** — a vendor choice per fleet, because the platform picks, or spreading and fan-out across vendors, which cost more. Search on private fleets or hosted search, both ruled out, and externally hosted browsers.
7. **Fit with existing features** — it compounds with "Allow all", the access card and the `image` gate. It must not destabilize the network policy's host rule, which every HTTP path now shares.
8. **Surface order** — API and runner first, then the app's card and Sources, then the CLI's lists, because both read the daemon's new shapes.
9. **Dashboard restraint** — "Sources" shows only when a run called a web tool; no search settings page exists.
10. **Confused-user next step** — a refused search names "Allow all" and `agentsfleet fleet network use <fleet> allow-all`; a refused page names `request_access`, and the card asks the person.

## Decomposition & alternatives (patch vs refactor)

- **Chosen shape:** the daemon's verbs first, so the runner's backend has a target. Then the tools, the host grant and the sources; the browser last, behind its spike.
- **Alternatives considered:**
  - Hybrid search, hosted where a provider offers it: ruled first, then replaced by Indy.
  - A random vendor per session with a consent prompt: declined; the platform holds the keys and the fleet's `http_egress` is the consent.
  - A runner that calls a vendor with a per-call key: declined; a tenant runner never holds a key.
  - CSS selectors as targets: declined; a model cannot know a selector it never read.
  - The CDP check as the only wall: declined; it misses WebRTC and DNS.
- **Patch-vs-refactor verdict:** a **refactor** because the hosted path leaves two published crates, search moves into the daemon, and the browser leaves `Env`.

## Discovery (consult log)

- > Owner (Indy, Nov 26, 2026): "4. I want to replace the engine first 5. Then the web search with parallel + other providers like opencode and the browse decision 6. so 2 milestones, in the same milestone i need the tools of guffbolt to be improved with the system prompts and such proposed like opencode" — context: the engine first; then this spec, with M259_002 for tools and prompts.
- > Owner (Indy, Nov 26, 2026): "3. Is headless chromium the simplest or anyothers equivalent to chromium" — context: answered below; `chrome-headless-shell` is the pick.
- > Owner (Indy, Nov 26, 2026): "bubblewrap must be retired if we do 3rd party sprites based firecraker or any sandbox or firecracker engine our own." — context: M258 retires it; Chromium then runs in the run's VM.
- > Owner (Indy, Nov 26, 2026): "I want to know how to improve ourselves for the Browser? is there any way else than the browser, the tool must be more like we do in sprites or our own.. just like our memory tool? Also for search Parallel is one, you should be able to do with others like opencode does? we could borrow from there So record the above two." — context: several vendors behind one trait; the browser built like memory.
- > Owner (Indy, Nov 26, 2026): "Hybrid", then "Does parallels offer search too", then "I think i wanna take the call to use like amp for websearch and avoid hybrid?" — context: our function-tool `web_search` on every wire; hosted search is deleted.
- > Owner (Indy, Nov 26, 2026): "i think though this is billable, it must be convered to the platform runtime cost?" — context: no usage line; the runtime fee covers vendor cost, and calls are counted.
- > Owner (Indy, Nov 26, 2026): "Why do you need screenshot", "when will you have this usecase? i am leaning towards a and b" — context: pixels only where text is not enough; the snapshot is the reading path.
- > Owner (Indy, Nov 22, 2026): "the tool can be cut on the browser side keep it in the current form, to get the browser working what do we need to do" — context: the three tool names stay. M253_004's earlier fold into one `browser` was never built (`afr_tools/src/catalog/mod.rs:131-135`).
- > Owner (Indy, Nov 26, 2026): "Essentially add missing features for guffbolt agent harness", "max 2 in 1 milestone for the guffbolt tool updates" and "I need the final scope to fix" — context: two Workstreams in this milestone.
- **Owner decisions, Nov 26, 2026, on the gap matrix** — accepted: Gemini grounding off, and no search on a `restricted` fleet. Page reading goes through a vendor on public fleets only.
- **Nov 27 owner decisions.** Firecracker only. Parallel Fast, Exa search fallback and platform-owned vendor keys. Indy subsequently authorized §§1–5 on this branch alongside M258 and kept the browser spike after merge.
- **Nov 27 owner direction.** Use the merged toolbox and the Firecracker spike evidence to design the browser.
  - D1. Indy decides the renderer sandbox after reviewing isolation and launch evidence.
  - D2. Verify boundary save, final capture and restore on merged M258. Preserve the workspace save, reap Chromium before final capture, and invalidate browser references after restore.
  - D3 (owner decision pending): recommend the safely displayable requested link and only the final origin on a redirected fetch. Strip sensitive arguments before persistence and suppress the redirect path and query. Use the requested link alone when the final origin is unknown.
  - D4: measure the Debian shell and dependencies in the single toolbox before deciding whether to raise its cap.
- **Denial and tool-offer scope.** Pending owner decision: limit a repeated request for the same denied host to a later human-initiated turn. The existing grant can reopen on a new request. For §2, keep the restricted-fleet refusal and explain “Allow all”. Revisit offer-time filtering when M259_002 builds its environment prompt.
- **Verify before live acceptance.** Confirm vendor retention and resale terms, Parallel’s returned extraction URL and rate-limit headers, vault provisioning, transport support, ephemeral profile behavior and the real Firecracker image size.
- **Known limit, needs an owner disposition** — no browser engine passes a bot wall. Every headless stack failed a Cloudflare managed challenge in an October 2026 test, and so did a headed browser on a cloud address. A vendor's page reader stays the route for reading those sites.
- **Cost monitoring.** Reservations bound the number of attempted dispatches. Vendor invoices settle charges. Cached results and requested content options can affect cost or freshness.
- **Search references.** OpenCode’s per-query attempted set and provider progress informed §1. Its random selection falls back on HTTP 429 and uses 60 seconds when Retry-After is missing. Fixed ordering, fallback on other vendor failures and cooldown only for a named wait are M259 decisions. See the pinned sources in Prior-Art.
- **Consults, browser** — the snapshot with references is where Playwright MCP, Chrome DevTools MCP, agent-browser and opencode all converged.
- **Engine choice** — `chrome-headless-shell`, version-pinned, driven by `chromiumoxide` 0.9.1, the most used maintained tokio CDP client. Firefox is blocked less when headless but has only WebDriver BiDi, with no maintained Rust client; Lightpanda stays dropped (AGPL-3.0, no pixels).
- **Corrections to the source specs:**
  - The catalogue holds 21 models at `679002666` (Chat 11, Gemini 2), not 20.
  - The sources test file is `recorded-run-resources.test.tsx`; `RunResources.test.tsx` does not exist.
  - The blast list adds `afr_agent/src/router/tests.rs:173,233` and `afr_agent/tests/providers/main.rs:51,202`.
- **Restructure record** — this spec takes §1 to §5 and §8 of the web search spec and the browser from the browser spec, both drafted on Nov 26, 2026 and removed by the Pull Request that adds this one. The web spec's §6, §7 and §9 moved to M259_002.
- **Model review, Nov 27.** Fable 5.2 supplied eleven findings. Verified the key collision, retry and reservation boundaries, pending/covered ambiguity, redirect privacy, call history persistence, and compute prerequisites against `ece273764` and `46723c018`. The review also cites `680a26110`; recheck that revision or its successor after merge.
- **Claude Code review, Nov 27.** Verified main and published M258 at `ece273764` and `46723c018`. Claude inspected the additional local-only revisions `680a26110` and `121dc6918`. Refresh the guest paths, runner policies, checkpoint behavior, image limits and wire version from merged main. The web tools can proceed independently of the browser spike.
- **Web verification, Nov 27.** The Postgres and NATS fleet suite passed 68 run-gate tests, including 14 daemon web cases. The HTTP route test verified that a restricted fleet or stale run cannot reserve a call. The runner client passed its single-dispatch, minimum-timeout and lost-response tests. The local reader verified the remaining deadline after extraction. The thread reload test recovered the same sources from the database with streaming disconnected. Four runner ledger tests verified source ordering, frame limits and masking, including a credential minted during the run. The dashboard source suites passed 28 tests. Tests used a controlled vendor endpoint. Live vendor samples and the browser part of §5.3 remain open.
- **Host grants, Nov 27.** Seven PostgreSQL approval tests covered simultaneous requests, same-name host and credential grants, and independent revocation. The publication test and both secret-holder tests passed. Five HTTP access tests exercised refused addresses, stale runs and repeated requests. Dashboard tests covered a direct host request, a redirect with a signed URL and a saved GitHub grant with no kind.
- **M258 work in progress, Nov 27.** At `49f57ef33`, the candidate action limits the toolbox image to 159,999,999 bytes. Use the limit and manifest that merge when comparing the baseline and browser image in §6. Chromium has not been built or measured. [Toolbox size check](https://github.com/agentsfleet/agentsfleet/blob/49f57ef33/.github/actions/build-toolbox/action.yml#L49-L55) · [Pinned manifest](https://github.com/agentsfleet/agentsfleet/blob/49f57ef33/scripts/toolbox/manifest.txt)
- **Repository checks, Nov 28.** All 6,485 Rust unit tests passed. The four package coverage gates passed with 6,682 tests passing and 24 CLI tests skipped. The regular integration run passed 1,646 cases. After fixture corrections, the migration privilege inventory and both concurrent tool-post tests passed on a fresh database. Both exclusive bus tests passed. One recovery drill remains open on this machine: the first runner could not seal its checkpoint because the configured daemon connection had no direct route to the CI R2 endpoint. Verify that drill on a host with direct R2 access before claiming the full integration gate.
- **Development vendor evidence, Nov 28.** Both platform keys authenticated a live search for IANA's example domains. Parallel Fast and Exa each returned HTTP 200 and five results with excerpts, including an IANA citation. Parallel Extract returned full content for a page and reported the originally requested URL for a known redirect. A reserved unreachable name produced `connect_error` with a null page status. A rate-limited page produced `http_error` with page status 429 inside an HTTP 200 response. Three direct reads of a changing public URL each produced a new value. Two Parallel extracts of that URL 20.7 seconds apart returned the same value. The successful API responses inspected exposed no quota or Retry-After header. The sanitized cases are in [the extraction fixtures](../../../rustd/crates/harness/af_providers/tests/decisions/fixtures/parallel_extract.json). Six adapter tests and the database-backed extraction test passed. Vendor-account throttling remains a separate observation.
- **Dashboard search evidence, Nov 28.** The hosted `prime-curious-otter` journey passed on its first attempt in 22.281 seconds at `343927d31`. One real fleet searched, read its first result, and reloaded the same citations from Sources. Its answering run reserved exactly one Parallel Fast search and one Parallel extract. The full dashboard suite reported 106 passed, four failed, two skipped and 14 did not run. The failures were in fleet-thread, careful-squirrel, queen-bee and stubborn-mule. [Hosted job](https://github.com/agentsfleet/agentsfleet/actions/runs/46114949902/job/140886570326) · [Playwright evidence](https://github.com/agentsfleet/agentsfleet/actions/runs/46114949902/artifacts/15252115276)
- **Fleet search conversation.** Open Conversation, then choose curious-otter under Your Fleets. Its [search conversation in the UX reference](../../human_app.html#curious-otter) shows the customer's question, the search and page read, the cited answer and the saved Sources. Desktop and mobile browser tests render the same conversation through the dashboard components and reload it. A duplicate untitled page read retains the validated search-result title. The hosted `curious-otter` journey passed on `009798a20` in 23.472 seconds on its first attempt. The daemon recorded 456 ms for Parallel Fast search and 94 ms for extraction. The answering run took 15.027 seconds, including three model turns and checkpoint retries between calls. The browser test also created the fleet, signed in, set its network access, checked the database, reloaded the chat and cleaned up. A person asked a research question without naming a tool. The chat showed the question, explanation and linked first result before and after reload, and Sources preserved the titles and URLs. The same run reserved one search and one extract. The full suite reported 111 passed, three failed (fleet-thread, careful-squirrel and stubborn-mule), two skipped and ten not run. [Hosted job](https://github.com/agentsfleet/agentsfleet/actions/runs/46117425664/job/140894262261) · [Playwright evidence](https://github.com/agentsfleet/agentsfleet/actions/runs/46117425664/artifacts/15253045531)
- **Redirect approval evidence, Nov 28.** Three daemon-and-runner scenarios passed on PostgreSQL and NATS. Approval with a retry carried the requested URL into a checkpoint-free continuation and fetched the destination once. Approval without a retry and denial produced zero destination DNS lookups, connections or requests. Every scenario recorded zero vendor dispatches and reservations. The saved tenant turn included a successful read only for the retry. Five thread-history, 63 approval and five runner-access regressions passed.
- **Vendor terms for rollout.** Parallel's customer terms cover API integration into a customer product subject to end-user protections and restrictions on reselling API access. Exa's MSA covers integration under an applicable order. Confirm the platform account's order and retention settings before routing customer queries under those terms. The development probes above used public documentation. [Parallel customer terms](https://parallel.ai/customer-terms) · [Exa MSA](https://exa.ai/msa)
- **Workstream 002.** The prompt, tool and image work continues in this PR alongside the web-tools work. [Active specification](M259_002_P1_API_CLI_DOCS_INFRA_UI_TRUTHFUL_PROMPTS_AND_IMAGES_IN_MESSAGES.md)
- **Merge reconciliation, Nov 30.** The search, extract and access routes remain registered in the merged route inventory and OpenAPI. The web-call migration, host grant and saved Sources are present alongside M258's replay changes. The merged error registry retains all ten web codes. [M258 merge](https://github.com/agentsfleet/agentsfleet/pull/877) · [Route inventory](../../../rustd/crates/daemon/afd_api/tests/route_inventory.rs) · [OpenAPI](../../../public/openapi.json)
- **Save notice evidence, Nov 30.** `env -u AGENTSFLEET_UI_ENV_FILE make test-unit-app` reported `Tests 3881 passed (3881)` across 405 files and 100% in all four coverage categories. The inherited environment-file path was unreadable. `make lint-app` passed the app lint and typecheck. The desktop and mobile Playwright run for save notices and the prototype's Conversation tab reported `4 passed (15.1s)`. [Save notice renderer](../../../ui/packages/app/components/domain/activity/messages/SaveNoticeElement.tsx) · [Prototype check](../../../ui/packages/app/tests/e2e/ux-review.spec.ts)
- **Spike preflight, Nov 30.** The merged guest agent and guest client source are at `d16dd891b`. The guest kernel pin is `6.18.65`, Firecracker is pinned at `1.18.0` and the trial calls for `chromiumoxide` `0.9.1`. The cloud host's `uname -r` reported `6.18.57`. Both the shell and Docker found `/dev/kvm` absent. The cloud network configuration reports Tailscale disabled and SSH did not resolve the dev runner. [Boot admission](../../../rustd/crates/runner/afr_engine_firecracker/src/kvm.rs) · [Guest pins](../../../scripts/toolbox/guest.txt)
- **Toolbox baseline, check 2.** Two local Ubuntu 24.04 builds through `scripts/toolbox/build.sh` produced byte-identical amd64 images. The measured EROFS size was 152,006,656 bytes, leaving 7,993,343 bytes under the 159,999,999-byte cap. SHA-256 was `3cb855c9d50ce1e31e99c59ff97bb47d7669efb272bd3677d8c5025d0c02977e`. The inventory contained 132 packages and 599 archive entries in 3,655,680 uncompressed bytes. The builder's runtime smoke passed. Syft 1.54.1 scanned the extracted image with its hash-verified package records and wrote 1,198 package entries. Grype 0.120.1 with `--only-fixed --fail-on critical` reported `No vulnerabilities found`. The hosted M258 build exercised the size and reproducibility gates on its own digest. [Merged builder](../../../scripts/toolbox/build.sh) · [M258 kernel checks](https://github.com/agentsfleet/agentsfleet/actions/runs/46361415403/job/141657289774)
- **Toolbox browser candidate, check 2.** A scratch manifest added `chromium-headless-shell` and `fonts-liberation` to the same Debian snapshot. The shell resolved to `156.0.8078.108-1~deb13u1`. The first install logged 243 distinct package setup names before the purge. Finalization repeatedly stopped before EROFS assembly. The candidate inventory tar reached at least 5,324,800 bytes against the builder's 4,194,304-byte gate. Compressed size, image digest, final inventory, scan and startup smoke remain unmeasured for this candidate. [Inventory gate](../../../scripts/toolbox/build.sh)
- **Guest stream preflight, check 4.** The existing process output channel can report `Omitted` when its unread buffer loses its middle. The default is 512 KiB of unread head and 512 KiB of unread tail per process. A lossless stream choice still needs the 5 MiB digest across a freeze. [Process client](../../../rustd/crates/runner/afr_guest_client/src/api/mod.rs) · [Output limits](../../../rustd/crates/protocol/af_guest_wire/src/output.rs)
- **Cloud runner access, Nov 30.** `GET http://proxy:8099/status` reported Tailscale `Running` and `routing_ready: true`. `CONNECT agentsfleet-dev-runner-ant:22` through `proxy:8088` returned HTTP 403 `vpn_no_ipv4`. The workspace has no `/dev/kvm`.
- **Dev runner access, Nov 30.** The Tailscale address Indy supplied reached port 22. `tailscale status --json` on the host reported the node name `zombie-dev-worker-ant`. The runner service was active with zero restarts, and querying `/dev/kvm` after opening it read-write returned API version 12. [M258 bare-metal deploy](https://github.com/agentsfleet/agentsfleet/actions/runs/46371410027/job/141692149922)
- **Deployed revisions, Nov 30.** The M258 deploy ran at `d16dd891b` and reported `PASS: agentsfleet-dev-runner-ant is ready`. The host reports runner and guest agent `0.90.0`, kernel `6.18.65` and Firecracker `1.18.0`. `sha256sum` verified the guest files against `guest.json` and measured the deployed 152,006,656-byte toolbox as `95a0073f230665bba975a3ba29e0ba2dcdbd971a71dc19afa6f9b0371500b61b`. [M258 bare-metal deploy](https://github.com/agentsfleet/agentsfleet/actions/runs/46371410027/job/141692149922)

  The spike used `afr_engine_firecracker::test_util::boot_host` in private mount and network namespaces. `git rev-parse` reported guest client tree `d92b0833d670625cbe721ae9d5b21f13b4c4b0ae` at both `6abed4a7` and `d16dd891b`.
- **Booted guest, checks 1 and 6.** `uname -r` reported `6.18.65`. The tenant had user and group IDs 1000, `CapEff` zero, `NoNewPrivs: 0` and `Seccomp: 0`. `/proc/config.gz` confirmed `CONFIG_USER_NS` is unset, and the tenant's `unshare(CLONE_NEWUSER)` returned `EINVAL`.

  The engine granted 2,147,483,648 bytes of memory. `/proc/meminfo` reported `MemTotal: 2038312 kB`, `df -B1 /dev/shm` showed 536,870,912 bytes, and `stat` showed `/run` is root-owned mode `0755`.
- **Guest streams, check 4.** A 5,242,880-byte binary echo across a tenant freeze and thaw lost 2,097,236 bytes with an active process-output reader and 2,097,232 bytes with a delayed reader. A separate virtual socket echoed all 5,242,880 bytes across the same freeze, with SHA-256 `16b632f11cf950dda67dc4c184a3f9e0aa1ffa4c18927bb8977e7da97ca25bca` at both ends. [Guest process client](../../../rustd/crates/runner/afr_guest_client/src/api/mod.rs) · [Virtual socket route](../../../rustd/crates/runner/afr_engine_firecracker/src/vsock.rs)
- **Chromium launch, checks 1 and 2.** The spike staged Debian `chromium-headless-shell` `156.0.8078.108-1~deb13u1` and its libraries under `/tmp` in a disposable guest using the deployed baseline image. The first scratch launch exited 127 until the loader path included the staged PulseAudio library directory. With that path, the default launch exited 1 with `No usable sandbox` and the `--no-sandbox` trial started.

  `SystemInfo.getProcessInfo` identified renderer process 100 in the port 443 policy trial. The guest reported user ID 1000, `CapEff` zero, `NoNewPrivs: 1` and `Seccomp: 0` for that process.
- **Client and screenshot, checks 3 and 4.** `Browser.getVersion` through `chromiumoxide` `0.9.1` reported `HeadlessChrome/156.0.8078.108`, revision `730482a940ce25ae7cf051320d8340e793acf8b9`, and protocol `1.3`. `Accessibility.getFullAXTree` returned the fixture's button, and a click located by its `backendDOMNodeId` updated the button.

  `Page.captureScreenshot` returned a 5,393,968-byte PNG. The separate virtual socket echoed the PNG across a freeze, with SHA-256 `005899b8c09a6f0ad45e0c1e71872c44fa5a2dac3a6367daf98575cbba49c82d` at both ends.
- **Snapshot size and memory, checks 5 and 6.** In the same guest, snapshots of saved IANA example-domain, Debian introduction, and Rust Book pages held 5,997, 32,501, and 3,185 bytes in the spike's compact format. The unfiltered accessibility trees held 97,711, 334,483, and 67,992 JSON bytes. The tool budget is 40,000 bytes.

  The cold first snapshot took 553 ms and a warm navigation and snapshot took 505 ms. The guest tenant cgroup used 685,568,000 bytes after one page and 843,567,104 bytes after ten open pages. These results came from a guest with a 2 GiB grant.
- **Checkpoints, check 7.** The engine reported `Busy` with Chromium open and published the boundary capture. The browser process group exited with 143, the engine reported `Quiet`, and the final capture published.

  Restoring brought back the final marker and removed the profile marker under `/dev/shm`. The old Chrome DevTools Protocol (CDP) target returned `send failed because receiver is gone`. The profile marker was absent after a guest restart.

  On a repeat with a fresh browser after restore, input through the old CDP session returned `Disconnected`. The fresh page received zero clicks from that input and one from its own session's positive control.
- **Fetch coverage, check 3.** CDP paused page and frame navigations as `Document`, image loads as `Image`, and a worker entry as `Other`. It paused the worker's fetch and the JSON posts as `Xhr`. WebSocket opened with interception active and produced no Fetch pause.

  The final matrix logged four `WS Invalid message` deserialization warnings on `allow_all` and four on `allow_list_egress`. A second `allow_list_egress` run captured the same four warnings as `Network.requestWillBeSentExtraInfo` and repeated the same Fetch decisions.
- **Origin policy, Dimensions 8.1, 8.2 and 8.4.** The shared guard refused the fixture's first port, `8443`. On `443`, the guard refused the unlisted host, a private name, and the metadata address by name and by literal under each policy.

  `allow_all` and `allow_list_egress` reached the listed origin with an admitted GET. The guard admitted `POST /body` with `{"allowed":true}` in both cases.

  The origin recorded zero form POSTs to `/same` and zero posts to `/body` with `{"allowed":false}`. Under `deny_all_egress`, the guard admitted the listed GET and Chromium returned `ERR_INTERNET_DISCONNECTED`. [Origin rule](../../../rustd/crates/harness/af_egress/src/origin/mod.rs)
- **Engine policy, Dimension 8.3.** In three Firecracker guests against a controlled origin, `allow_all` reached both public test addresses over TCP and UDP. `deny_all_egress` reached none. `allow_list_egress` reached its listed address alone, blocked the unlisted address's WebSocket and WebRTC traffic, and blocked a request sent after the CDP session dropped.

  `allow_all` reached the unlisted public address by WebSocket, WebRTC and an HTTPS request after the CDP session dropped. This gives a restricted fleet no browser on that assignment. All three policies blocked the private and metadata fixture addresses. The allowlist admitted the listed address by its raw IP as well, so this trial gives no hostname-level proof for origins sharing an address.

  `getent` resolved the listed hostname through the `allow_list_egress` names drive. The `allow_all` guest had zero nameserver lines and could reach the fixture by address. The toolbox builder empties `/etc/resolv.conf`, which the public plan retains. [Toolbox builder](../../../scripts/toolbox/build.sh) · [Firecracker network](../../../rustd/crates/runner/afr_engine_firecracker/src/engine/build.rs)
- **Policy trial teardown.** The guest client logged `agent_link_failed` during teardown with an open call or process in each policy. The harness reported `remaining_lane_objects=[]`. A post-trial service check reported the deployed runner still active at PID 797167 with zero restarts.
- **Closure sizing, Nov 30.** The M258 workflow archive matched its reported SHA-256. Its 152,006,656-byte toolbox matched deployed digest `95a0073f230665bba975a3ba29e0ba2dcdbd971a71dc19afa6f9b0371500b61b`. [M258 toolbox archive](https://github.com/agentsfleet/agentsfleet/actions/runs/46371410027/artifacts/15354248763)

  `mkfs.erofs` with the toolbox's compression settings produced 104,022,016 bytes for the pinned Chromium executable alone. Adding it to a scratch copy of the deployed root produced 255,787,008 bytes. That exceeded the toolbox cap by 95,787,009 bytes before adding browser dependencies.

  The pinned Debian snapshot resolved 102 additional packages for `chromium-headless-shell`, `chromium-sandbox` and `fonts-liberation` after excluding exact matches in the deployed toolbox inventory. Their full contents occupied 254,836,736 bytes in a separate EROFS. The scratch copy combining them with the deployed root occupied 406,093,824 bytes.

  `fsck.erofs` passed on all four sizing copies. These copies used raw package contents for sizing, with release pruning, inventory validation, signing and scanning still required for a candidate.

  A separate inventory estimate from the 102 package archives measured 1,679,360 bytes uncompressed. The estimated release JSON measured 368,452 bytes. Both estimates fit the existing inventory and release JSON limits.
- **Separate image proposal.** Keep the toolbox cap at 159,999,999 bytes. Give the separate Chromium image a 280,000,000-byte cap, leaving 25,163,264 bytes above the measured sizing copy. Keep the 4 MiB inventory and 1 MiB release JSON limits per image.

  The proposed browser manifest would name its compatible toolbox digest. The runner would verify both signed manifests and attach the Chromium image read-only for eligible runs. The two images would have a combined ceiling of 439,999,999 bytes per release.
- **Toolbox decision, Nov 30.** Indy wrote, "i am ok to make the package bigger MB around 425MB or so" and asked for acceptance to pass. The candidate uses one toolbox with a 425,000,000-byte cap. The renderer sandbox remains a requirement for browser launch.
- **Toolbox candidate build, Nov 30.** `make toolbox-image` on Ubuntu 24.04 produced a 399,237,120-byte EROFS with SHA-256 `36fe645e9cd5b1d8def79e5dce5c7c5ef573c5b08afafdb7f6e46d900d60b28a`. `fsck.erofs` and the builder's existing runtime smoke passed. Both `chromium-headless-shell` and `chromium-sandbox` resolved to `156.0.8078.108-1~deb13u1`.

  The candidate held 233 packages, 1,055 inventory entries and 5,324,800 raw inventory bytes. Its release manifest had 1,281,200 bytes. The revised bounds are 2,051 entries, 6 MiB of raw inventory and 2 MiB of release JSON.

  A repeat build matched the image digest. Grype reported 123 fixable Critical matches across the three Chromium packages, including a fix in `156.0.8078.114-1~deb13u1`. [Toolbox builder](../../../scripts/toolbox/build.sh) · [Candidate action](../../../.github/actions/build-toolbox/action.yml)
- **Patched toolbox.** The Debian security snapshot `20261127T221451Z` updates only Chromium Common, Headless Shell and Sandbox to `156.0.8078.114-1~deb13u1`. The image measured 399,237,120 bytes with SHA-256 `9ca0b51134a5f7e71641aed2b2df12683bc1b72061553202c87cf018ab634793`. [Snapshot packages](https://snapshot.debian.org/package/chromium/156.0.8078.114-1%7Edeb13u1/)

  Two builds produced byte-identical images and 1,281,252-byte manifests. Both passed `fsck.erofs` and the toolbox tool smoke. The audited inventory held 233 packages, 1,055 entries and 5,324,800 bytes.

  Grype 0.120.1 returned `No vulnerabilities found` with a fresh database and `--only-fixed --fail-on critical`.
- **Packaged renderer sandbox.** The patched image rendered the smoke page on Firecracker 1.18.0 with kernel 6.18.65 and `CONFIG_USER_NS` unset. The launch used the root-owned `chrome-sandbox` at mode `4755` and required sandboxing. The guest used a 2 GiB memory grant.

  `SystemInfo.getProcessInfo` identified renderer 48. Its process status held UID 1000, `NSpid: 48 4`, zero effective capabilities, `NoNewPrivs: 1`, `Seccomp: 2` and one filter. The smoke exited 0 and the test engine removed the disposable guest.

  A second Chromium run clicked the fixture link by accessibility node ID and read the new title. It captured a 5,777-byte PNG. The tenant cgroup used 512,716,800 bytes with one fixture page and 621,084,672 bytes with ten.
- **Network policy replay.** On the patched image, `allow_all` reached both public fixture addresses over TCP and UDP, `deny_all_egress` reached neither, and `allow_list_egress` reached only the listed address. All three blocked the private and metadata fixtures.

  Chromium's request interceptor admitted the listed GET and the allowed JSON POST. The origin received zero refused form posts and zero refused JSON bodies. The allowlist blocked the unlisted WebSocket and the unlisted request after the DevTools session dropped.

  The unrestricted trial used a literal fixture address because its guest had zero nameservers. The allowlist resolved the listed name through its names drive. These trials prove address-level enforcement for the engine.
- **Browser loading check.** The deployed toolbox's ELF loader listed 73 shared-library mappings for `chromium-headless-shell` and two for `chrome-sandbox`. Every mapping came from the unpacked toolbox or browser packages. This checked loader resolution on the cloud host with Chromium still unstarted.
- **Runner access on resume.** SSH reached `zombie-dev-worker-ant` through Tailscale. The host reported KVM API 12 and the systemd service stayed active at PID 813641 with 127 recorded restarts. The installed runner and guest were 0.90.0 and the guest files matched `guest.json`.
- **Source ledger, Dimension 5.3.** Five tests passed at `6abed4a7` with `cargo test --locked -p afr_agent --lib ledger::source_tests::`. They cover signed redirect and title redaction, matching live and saved sources, and whole-link omission at the frame limit. [Ledger tests](../../../rustd/crates/runner/afr_agent/src/ledger/source_tests.rs)

  All seven `integration_tool_trace` cases passed on PostgreSQL and NATS. The redirected-fetch fixture posted safe URLs, then read the same sources from the saved turn and item APIs. The Dec 1 integration run passed that case and added the same check for browser click sources. [Integration tests](../../../rustd/crates/e2e/af_e2e/tests/integration_tool_trace/sources.rs)
- **Renderer approval, Dec 1.** Indy wrote “Okay signed off approved” for the packaged `chrome-sandbox` helper with Chromium 156.0.8078.114 on the pinned Firecracker guest. The launch requires renderer sandboxing.
- **Public browser exercise, Dec 1.** The patched toolbox booted in a disposable Firecracker guest on `zombie-dev-worker-ant`. With the Chrome DevTools Protocol running over the guest's virtual socket, the runner opened IANA’s Example Domains page and clicked its IANA-managed Reserved Domains link by its snapshot reference. The destination snapshot named the new title and committed URL. The previous reference returned `stale_ref`, the metadata address returned `blocked_address`, and the command returned a 60,545-byte PNG. The browser process reported its exit and the test lease reported `remaining_lane_objects=[]`. [Browser actions](../../../rustd/crates/runner/afr_supervisor/src/browser/page.rs)
- **Acceptance setup, Dec 1.** `make acceptance SUITE=e2e` in the cloud workspace stopped with `/dev/kvm` missing. The hosted acceptance job selects a toolbox signed on `main`. Its latest archive is from the revision before the Chromium toolbox. [Hosted toolbox archive](https://github.com/agentsfleet/agentsfleet/actions/runs/46395812446/artifacts/15367121227) · [Toolbox selection](../../../.github/workflows/acceptance-on-demand.yml)
- **Network policy rerun, Dec 1.** After sign-off, the three isolated Firecracker trials passed their Chromium and origin-log assertions again. The test lease reported no remaining objects. `systemctl show agentsfleet-runner` reported `ActiveState=active`, `MainPID=813641` and `NRestarts=127` before and after the rerun on `zombie-dev-worker-ant`.
- **Conversation prototype, Dec 1.** Choose `nosy-magpie` under Your Fleets in Conversation. Search results appear in the expanded search step and the Sources panel. The thumbnail below “Viewed a screenshot” opens the sample PNG in a viewer. Six focused desktop and mobile Playwright checks passed, including dismissal, keyboard focus and reload. [Conversation design](../../human_app.html#nosy-magpie) · [Preview tests](../../../ui/packages/app/tests/e2e/ux-review.spec.ts)
- **Browser acceptance fixture, Dec 1.** Playwright discovered `prime-nosy-magpie`. The fixture checks a Messages model's open, reference click and screenshot calls, then reads the clicked source before and after a dashboard reload. The full journey awaits the hosted Chromium toolbox. [Acceptance fixture](../../../ui/packages/app/tests/e2e/acceptance/prime-nosy-magpie.spec.ts)
- **Integration runs, Dec 1.** The first parallel lane passed 1,711 cases and failed the cron health case when deployment-wide schedule counts changed between reads. The cron case passed on a clean database by itself. [Cron health case](../../../rustd/crates/daemon/afd_cron/tests/integration_health.rs)

  A clean rerun at `e483c5fb1` passed all 1,712 shared PostgreSQL and NATS cases, including both source reloads, and all three exclusive NATS cases.
- **Hosted dev close-out verification, Dec 14, 2026.** All 4 Dead Code Sweep greps returned 0 matches on `main` (`06554060d3`). `prime-research-chat.spec.ts` (consolidating `curious-otter` and `nosy-magpie`) passed 7 of 7 live on `https://api-dev.agentsfleet.net` / `https://app-dev.agentsfleet.net` across deploys `49158181748`, `49164965831`, and `49177036080` (`anthropic/claude-haiku-5-5`), covering `web_search` + `web_fetch` + reloadable Sources + single search/extract reservations (`:187`) and `browser_open` + reference `click` + `screenshot` + destination source verification (`:242`). Continuous Integration (`CI`) `dry-app` (`151230898097`, `151266905920`) and `test-unit-app` passed. Stays in `docs/v2/active/` solely because `R11` Verify specifies `make acceptance SUITE=all` (`exit 0`), pending either full `SUITE=all` green or owner sign-off to scope `R11` to `prime-research-chat.spec.ts`.
- **Deferrals and transfers** — none. Each one needs an owner quote below, as `> Owner (<name>, <MMM DD, YYYY HH:MM>): "<quote>" — context: <item, why>`.
