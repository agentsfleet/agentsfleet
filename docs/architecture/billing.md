---
type: explanation
audience: contributor
verified: 2026-12-11
product_version: 0.110.0
executable: false
---

# Billing: how an account pays for its fleets' runs

> A build can return `202 Accepted` and still fail for lack of credit.
> [Check the turn's failure reason](#when-the-balance-runs-out) or [trace a charge](#the-usage-report).
> See the [architecture index](./README.md) for related topics.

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
| Is there a per-fleet budget? | No. All fleets in the account share its balance. | `WorkKey::FleetRun` |
| Where do prices live? | In the model catalogue, as dated tiers per model | `model.platform_model_prices` |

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
The daemon measures run time itself on report or host-connection reap (bounded by the connection heartbeat deadline and stamped with `billed_at`).

Each event carries a kind (`af_wire::usage::LineKind`): `model`, `runtime` or `decision`.
The unique key `(run_id, kind, seq)` on `billing.usage_events` combined with `ON CONFLICT DO NOTHING` and Postgres's `REFERENCING NEW TABLE AS inserted` transition table guarantees idempotency: replayed `Up::UsageReport` or report frames omit conflicting rows from `inserted` and never double-deduct `billing.wallets` or double-count `billing.usage_daily`.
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
| Tokens | Each category at its rate per million, rounded up separately | You pay your provider directly. |
| Unknown price | tokens counted in `unpriced_token_count`, never charged | not applicable |

The [model settings](./models.md) determine whether the fleet uses a platform key (`platform`) or your own key (`self_managed`).
Either way, the run time fee covers web searches and page extraction.
The [reservation for each vendor call](./runner_protocol.md#run-payload-and-fenced-verbs) adds no separate charge.

The daemon prices input, cache reads, three kinds of cache writes and output separately.
It rounds each category up, adding less than one nanodollar per category to a usage line.
If a cache write lacks a lifetime, the daemon uses the rate for unspecified lifetimes or leaves those tokens unpriced.

The daemon selects the rate in effect when the request ran.
For models with several rates by context size, it uses the full prompt size.
It limits the reported time to the run's duration so a runner cannot backdate a request to get a lower rate.

Each replica caches prices by key type, provider, model and catalogue version.
If the catalogue changes before the write, the database rejects the stale price.
If the catalogue read fails, the daemon charges for run time and logs the tokens as unpriced (`run_tokens_unpriced`).

### Direct atomic settlement and deadlock safety

`afd_billing::biller::Biller` is the seam every spending check goes through, implemented by `LedgerBiller` and held as `Arc<dyn Biller>`.
`billing.usage_events_settle()` updates locks strictly in Directed Acyclic Graph (DAG) order:
1. `billing.usage_daily` upsert.
2. `UPDATE`-first `fleet.activity_counters` (taking zero `fleet.fleets` lock on the hot path; inserts only if the counter row is missing).
3. Leaf `billing.wallets` debit ordered by `tenant_id` (out-degree 0 — never acquires another table lock afterward).

This lock order never deadlocks with concurrent `loops.threads`, `loops.runs`, or `fleet.fleets` deletes (verified by a 50-way concurrent single-tenant wallet stress test in Postgres 19).

### When the balance runs out

| Moment | What happens |
|---|---|
| Assignment | `LedgerBiller::check` sees `balance_nanos <= 0` (`Funds::Short`); the turn settles into `loops.messages` with `status = 'failed', failure_reason = 'balance_exhausted'`; the fleet stays `active` |
| Mid-run (`Up::UsageReport`) | Synchronous debit pushes `balance_nanos <= 0`, stamps `exhausted_at`, and the daemon immediately pushes `Down::Cancel` to the runner |
| Later grant | The grant repays any negative debt first; blocked turns are not replayed |

After adding credit, send the message again or repeat the event that triggered the build.
A turn that ran out of credit has no approval card to answer, so it cannot resume that way.

`agentsfleet usage show` prints `⚠ Out of credits`, a link to the billing page and the most recent charges.
A missing wallet blocks reservations just like an empty wallet.
The daemon still records usage and includes it in totals, but it has no wallet to debit.

### The usage report

The dashboard's billing page (`/settings/billing`) reads one report covering the account across its workspaces.
The report reads `billing.usage_daily`, maintained synchronously by `billing.usage_events_settle()` (counting runs via `run_opened` on `billing.usage_events`), never the raw ledger.

| Table | One row per |
|---|---|
| `billing.usage_daily` | Each tenant, day in Coordinated Universal Time (UTC), fleet and model. The row holds charges, token counts, run time, unpriced tokens and run count. |

An event belongs to the UTC day it was created.
A run counts once, on the UTC day of its first `run_opened` usage event.
The rollup has no foreign keys, so an event for a deleted fleet or payer still lands, and `billing.usage_daily` can be rebuilt from `billing.usage_events`.

Daily totals have no foreign keys to the fleet or account.
The worker can still add late charges after deletion and rebuild the totals from `billing.usage_events`.
Each event keeps the fleet's name at the time of the write.

The four `billing:read` routes in `public/openapi.json` serve different purposes.

- Read the wallet snapshot to check the account balance.
- Use `GET /v1/tenants/me/billing/reports/current` for settled totals. The response uses `private, no-store`.
- Use `GET /v1/tenants/me/billing/charges` for individual events from `billing.usage_events`. The newest entries come first, with pagination by `(created_at, id)`.
- The retired route for an activity's charges returns `410 Gone` with `UZ-REQ-003`.

For today’s totals, request `GET /v1/tenants/me/billing/reports/current?period=today`.
The report also accepts `week` or `month` for `period`. Use `fleet_id` to select a fleet and `through_at` to choose the last UTC day to include.

The API rejects `model` and `activity_type`, including `activity_type=runtime`.

The report's `activity_count` counts runs across the period and for each fleet.
The API returns the original charges as integer nanodollar strings, even if prices have since changed.
For runs on your own key, the report shows run time charges only.

## Limits

- **Parallel soft overdraft.** Concurrent runs started while `balance_nanos > 0` can each complete one in-flight model step before `Up::UsageReport` observes `balance_nanos <= 0` and sends `Down::Cancel`. Debt is preserved as a negative `balance_nanos` and refuses subsequent work until repaid.
- **One fleet can drain the account.** The balance bounds the tenant, not how its fleets share it. A fleet that schedules itself or loops on tools can spend the whole balance.
- **Database outages fail closed at assignment.** `LedgerBiller::check` refuses new work while Postgres is unreachable instead of issuing unbounded credits.
- **No purchase flow.** Credits arrive only as the starter grant or a manual grant; the schema has no purchase table.

## Related pages

- [Models and provider keys](./models.md)
- [Runner messages and timing](./runner_protocol.md)
- [Billing tables](./postgres_schemas.md#billing)
- [Cost metrics](./observability.md)
- [Database statement timeouts](./concurrency.md)
