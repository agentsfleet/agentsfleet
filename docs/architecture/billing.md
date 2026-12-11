---
type: explanation
audience: contributor
verified: 2026-12-11
product_version: 0.110.0
executable: false
---

# Billing: how an account pays for its fleets' runs

> Read this when you need to know when an account is charged, what a charge costs, or why a turn was refused for money. Parent: [`README.md`](./README.md) · Model choice and provider keys: [models](./models.md).

## What it is

Every account (a tenant) has one wallet (`billing.wallets`): a single signed `balance_nanos` column (1 United States Dollar (USD) = 1,000,000,000 nanos).
A fleet's run streams model usage mid-run via `Up::UsageReport` and records final runtime on report or connection reap into strictly append-only `billing.usage_events`.
A statement-level Postgres `AFTER INSERT` trigger (`billing.usage_events_settle()`) atomically settles every newly inserted batch into `billing.usage_daily`, `fleet.activity_counters`, and `billing.wallets` inside the same transaction — with zero reservation tables and zero background polling tasks.

| Question | Answer | Where in code |
|---|---|---|
| What unit is money in? | Nanos, as a signed 64-bit integer; below zero is a debt | `billing.wallets.balance_nanos` |
| Who pays? | The account that owns the fleet's workspace | `afd_billing` |
| When is money checked and settled? | Fail-closed start gate reads `balance_nanos > 0`; `billing.usage_events_settle()` debits `billing.wallets` synchronously on every `billing.usage_events` insert | `LedgerBiller` (`afd_billing::biller`) and `20261108124610_billing_usage_daily.sql` |
| When is a turn refused? | At assignment when `balance_nanos <= 0` or Postgres is unreachable (settling `balance_exhausted`), and mid-run on `Up::UsageReport` when the updated balance reaches `<= 0` via immediate `Down::Cancel` | `afd_billing::biller`, `afd_gateway` |
| Can a balance go negative? | Yes; parallel starts or a single large model call can create a bounded soft overdraft (`debt`), which stamps `exhausted_at`, triggers `Down::Cancel`, and refuses new work until a grant repays it | `billing.usage_events_settle()` |
| What does a new account get? | A one-time starter grant, 25 USD | `STARTER_CREDIT_NANOS` in `afd_tenant`'s signup module |
| Is there a per-fleet budget? | No; the payer's balance is the only ceiling | `WorkKey::FleetRun` is the only kind of work |
| Where do prices live? | In the model catalogue, as dated tiers per model | `model.platform_model_prices` |

This page quotes no dollar rates; the authenticated billing surface serves them.

## Why it exists

One signed integer that drains synchronously on every settled usage event is the simplest money model a person can predict and an operator can verify.
There are no plan tiers, no reservation tables, and no background settlement lag.
A refill is a grant that adds to `balance_nanos`; a future paid plan would be a larger grant, never a branch in pricing.

## How it behaves

### How a run is charged

```text
assign (LedgerBiller start gate) ──► Up::UsageReport (per model call) ──► report (or host reap)
  │                                    │                                    │
  │                                    ├─ INSERT billing.usage_events       ├─ INSERT final runtime event
  │                                    │  (ON CONFLICT DO NOTHING)          │  (ON CONFLICT DO NOTHING)
  │                                    ├─ trigger billing.usage_events_settle():
  │                                    │    1. UPSERT billing.usage_daily
  │                                    │    2. UPDATE-first fleet.activity_counters (no fleet.fleets lock)
  │                                    │    3. UPDATE billing.wallets ORDER BY tenant_id (leaf lock)
  │                                    └─ if balance_nanos <= 0: immediate Down::Cancel
  └─ balance_nanos <= 0 or DB outage? fail closed (refuse start / `balance_exhausted`)
```

The runner reports one line per provider request over the runner stream via `Up::UsageReport { attempt_id, fencing_token, seq, lines }` (`af_wire::usage::RequestUsage`) and receives `Down::UsageAck { attempt_id, recorded_through }`.
The daemon measures run time itself on report or host-connection reap (bounded by the connection lease deadline and stamped with `billed_at`).

Each event carries a kind (`af_wire::usage::LineKind`): `model`, `runtime` or `decision`.
The unique key `(work_type, work_id, kind, seq)` on `billing.usage_events` combined with `ON CONFLICT DO NOTHING` and Postgres's `REFERENCING NEW TABLE AS inserted` transition table guarantees idempotency: replayed `Up::UsageReport` or report frames omit conflicting rows from `inserted` and never double-deduct `billing.wallets` or double-count `billing.usage_daily`.
`billing.usage_events` is strictly append-only (no `UPDATE` or `DELETE`).

Message intake stays asynchronous (`202 Accepted`): receiving a turn checks no wallet.
At assignment, `LedgerBiller` reads `billing.wallets.balance_nanos` and fails closed on zero/negative balance (`Funds::Short`) or database outage (`OnFault::Retry`).
Mid-run exhaustion detected right after `Up::UsageReport` settlement immediately pushes `Down::Cancel` to the runner.

A person's **Stop** marks the attempt and tells it to end.
It does not undo provider work already started, and the usage already spent is still logged and debited.

### How a line is priced

`afd_billing::price::Rater` prices every line from one model's price book.
The rater loads the model's `PriceBook` and returns a `RatedLine` with the charge and any unpriced tokens.

| Part | Platform model | Your own model key |
|---|---|---|
| Run time | `RUN_NANOS_PER_SEC` × seconds, rounded up | the same |
| Tokens | each category at its rate per million, each rounded up on its own | nothing; you pay your provider |
| Unknown price | tokens counted in `unpriced_token_count`, never charged | not applicable |

The runtime fee covers web search and page extraction for either model posture.
Each paid vendor call's reservation adds no billing line; [runner protocol](./runner_protocol.md#run-payload-and-fenced-verbs) describes it.

A posture is either `platform` or `self_managed`; [models](./models.md) explains which a fleet gets.
Token categories are input, cache read, the three cache-write classes and output.
Rounding each category up means the platform never under-bills and over-bills by at most one nano per category per line.

The price row is chosen by the request's instant and, for context tiers, by its whole prompt size.
The daemon clamps the instant to the run's window, so a runner cannot backdate a request into a cheaper range.
A cache write with no named lifetime bills at the tier's unspecified-lifetime rate, or stays unpriced if the tier has none.

Each daemon replica caches a price book under (posture, provider, model, catalogue version).
A statement that prices from a cached book writes nothing if the catalogue version moved, so a stale rate never charges.
A catalogue read that fails still charges run time and logs the tokens as unpriced (`run_tokens_unpriced`).

### Direct atomic settlement and deadlock safety

`afd_billing::biller::Biller` is the seam every spending check goes through, implemented by `LedgerBiller` and held as `Arc<dyn Biller>`.
`billing.usage_events_settle()` updates locks strictly in Directed Acyclic Graph (DAG) order:
1. `billing.usage_daily` upsert.
2. `UPDATE`-first `fleet.activity_counters` (taking zero `fleet.fleets` lock on the hot path; inserts only if the counter row is missing).
3. Leaf `billing.wallets` debit ordered by `tenant_id` (out-degree 0 — never acquires another table lock afterward).

This lock order never deadlocks with concurrent `exec.lanes`, `exec.attempts`, or `fleet.fleets` deletes (verified by a 50-way concurrent single-tenant wallet stress test in Postgres 19).

### When the balance runs out

| Moment | What happens |
|---|---|
| Assignment | `LedgerBiller::check` sees `balance_nanos <= 0` (`Funds::Short`); the turn settles into `exec.messages` with `status = 'failed', failure_reason = 'balance_exhausted'`; the fleet stays `active` |
| Mid-run (`Up::UsageReport`) | Synchronous debit pushes `balance_nanos <= 0`, stamps `exhausted_at`, and the daemon immediately pushes `Down::Cancel` to the runner |
| Later grant | The grant repays any negative debt first; blocked turns are not replayed |

A payer with no wallet row is refused like an empty wallet; its lines are still logged and rolled up with nothing debited.
`agentsfleet usage show` prints `⚠ Out of credits` with the billing page link, then the most recent charges.

A balance-blocked turn is final.
To get the missed work answered, the person sends the message again or re-triggers the source.
A continuation follows only a card's answer, and a balance block has no card.

### The usage report

The dashboard's billing page (`/settings/billing`) reads one report covering the account across its workspaces.
The report reads `billing.usage_daily`, maintained synchronously by `billing.usage_events_settle()` (counting runs via `attempt_opened` on `billing.usage_events`), never the raw ledger.

| Table | One row per |
|---|---|
| `billing.usage_daily` | tenant, Coordinated Universal Time (UTC) day, fleet and model: money, token quantities, runtime, line count, and run count |

An event belongs to the UTC day it was created.
A run counts once, on the UTC day of its first `attempt_opened` usage event.
The rollup has no foreign keys, so an event for a deleted fleet or payer still lands, and `billing.usage_daily` can be rebuilt from `billing.usage_events`.

`public/openapi.json` lists the four `billing:read` routes: the wallet snapshot, the current report, the raw charges (`GET /v1/tenants/me/billing/charges`, served from `billing.usage_events`) and an activity's charges.
The report is sent `private, no-store`, raw charges are newest first and keyset-paged by `(created_at, id)`, and an activity's charges always answer `410 Gone` with `UZ-REQ-003`.

The report takes `period` (`month`, `week` or `today`), `fleet_id`, `activity_type` and `through_at`.
`activity_type` accepts only `runtime`; a `model` parameter is refused rather than ignored.
`activity_count` is the number of runs, on the totals and on each fleet group.

Amounts cross the API as integer nanodollar strings and are never recomputed from today's rates.
A row keeps the fleet's name as it was when written, so history survives the fleet's deletion.
Usage on your own model key appears as run time only; your provider bills the tokens.

## Limits

- **Parallel soft overdraft.** Concurrent runs started while `balance_nanos > 0` can each complete one in-flight model step before `Up::UsageReport` observes `balance_nanos <= 0` and sends `Down::Cancel`. Debt is preserved as a negative `balance_nanos` and refuses subsequent work until repaid.
- **One fleet can drain the account.** The balance bounds the tenant, not how its fleets share it. A fleet that schedules itself or loops on tools can spend the whole balance.
- **Database outages fail closed at assignment.** `LedgerBiller::check` refuses new work while Postgres is unreachable instead of issuing unbounded credits.
- **No purchase flow.** Credits arrive only as the starter grant or a manual grant; the schema has no purchase table.

## Related pages

- [Models and provider keys](./models.md)
- [Runner protocol](./runner_protocol.md): renewal frames and run timing
- [Postgres schemas](./postgres_schemas.md): the `billing` schema
- [Observability](./observability.md): the cost metric families
- [Concurrency](./concurrency.md): the API login role's statement bounds
