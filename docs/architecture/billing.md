---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Billing: how an account pays for its fleets' runs

> Read this when you need to know when an account is charged, what a charge costs, or why a turn was refused for money. Parent: [`README.md`](./README.md) · Model choice and provider keys: [models](./models.md).

## What it is

The account that owns the workspace pays for run time.
With a platform model, the account also pays for tokens.
With your own model key, your provider bills you for tokens.

Each account has one wallet in `billing.wallets`.
Available credit is `balance_nanos - reserved_nanos`.
The wallet reserves credit for daemon replicas and individual run attempts.

| Question | Answer | Where in code |
|---|---|---|
| What unit is money in? | One United States dollar (USD) equals 1,000,000,000 nanodollars. The wallet uses signed 64-bit integers. | `billing.wallets.balance_nanos` and `reserved_nanos` |
| When does the account pay? | For platform models, the daemon reserves credit at assignment. A background worker applies charges in batches. | `TrancheBiller` and `afd_billing::settler` |
| When does a turn fail for lack of credit? | If the initial reservation fails, the turn ends with `balance_exhausted`. If credit runs out during a run, the daemon sends `Down::Cancel`. | `afd_billing::tranche`, `afd_gateway` |
| Can a balance go negative? | Yes. A model call can cost more than the remaining credit. The next grant pays off the debt first. | `billing.settle_usage_events()` |
| What does a new account get? | A one-time starter grant, 25 USD | `STARTER_CREDIT_NANOS` in `afd_tenant`'s signup module |
| Is there a per-fleet budget? | No. All fleets in the account share its balance. | `WorkKey::FleetRun` |
| Where do prices live? | In the model catalogue, as dated tiers per model | `model.platform_model_prices` |

## Why it exists

A grant adds credit to the account.
The pricing functions use the model's rates and the run's usage.
There are no plan tiers or included turns.

Each replica can spend from a reserved share of credit, called a tranche.
This lets fleets make concurrent model calls without locking the wallet for every call.
The daemon records each charge in `billing.usage_events` so the billing worker can resume after a crash.

## How it behaves

### How a run is charged

```text
assign (credit tranche / hold check) ──► Up::UsageReport (per model call) ──► report (or host reap)
  │                                        │                                    │
  │                                        ├─ appends to billing.usage_events   ├─ appends final runtime event
  │                                        │  + billing.usage_settlement_queue  │  + marks hold settle_ready
  │                                        └─ on exhaustion: immediate Down::Cancel
  └─ insufficient available balance? settle inbox turn into exec.messages with `failure_reason = balance_exhausted`

`billing_settler` waits 2 seconds between passes by default
  billing.settle_usage_events(500, 'high', 'mid')   SECURITY DEFINER
    → claims and deletes rows from billing.usage_settlement_queue (FOR UPDATE SKIP LOCKED)
    → upserts billing.usage_daily (run_count counted via `attempt_opened`)
    → updates fleet.activity_counters (event_count + budget_used_nanos)
    → releases expired/depleted billing.credit_tranches and settled billing.credit_holds
    → debits billing.wallets.balance_nanos and releases reserved_nanos in tenant_id order
```

The runner sends one usage line per provider request in `Up::UsageReport`.
The daemon replies with `Down::UsageAck` to confirm which lines it recorded.
See [runner protocol](./runner_protocol.md#host-connection-lease-and-streaming-usage) for the fields.

The daemon measures run time when the runner reports the result or the host connection expires.
It caps the chargeable interval at the lease deadline and records `billed_at`.

To check a repeated usage report, look up `(run_id, kind, seq)` in `billing.usage_events`.
The event kind is `model`, `runtime` or `decision` (`af_wire::usage::LineKind`).
Postgres skips a second insert with the same key, so the retry adds no charge.

Settlement removes processed entries from `billing.usage_settlement_queue`.
It leaves the original usage events intact.

The API accepts a message (`202 Accepted`) before checking the wallet.
At assignment, `TrancheBiller` checks whether a tranche or a hold can cover the platform model run.
See [when the balance runs out](#when-the-balance-runs-out) for the failure and recovery steps.

A person's **Stop** marks the attempt and tells it to end.
It does not undo provider work already started, and the usage already spent is still logged and settled.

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

### Credit tranches, per-attempt holds, and fail-closed authorization

`afd_billing::biller::Biller` is the seam every spending check goes through, implemented by `TrancheBiller` and held as `Arc<dyn Biller>`.

Tiered thresholds are configured in Tom's Obvious Minimal Language (TOML) under `[billing]` using `*_nanodollars` keys ([configuration reference](./config_reference.md#billing)):

| Available balance (`balance_nanos - reserved_nanos`) | Mechanism | Default size | Contention profile |
|---|---|---|---|
| ≥ $100 (`tranche_high_threshold_nanodollars`) | Per-replica `billing.credit_tranches` lease (30 s Time-to-Live (TTL)) | $5 (`tranche_high_size_nanodollars`) | Zero per-call wallet locks; one wallet update per $5 replenishment |
| $10–$100 (`tranche_mid_threshold_nanodollars`) | Per-replica `billing.credit_tranches` lease (30 s TTL) | $1 (`tranche_mid_size_nanodollars`) | One wallet update per $1 replenishment |
| < $10 | Per-attempt `billing.credit_holds` row | $0.25 (`credit_hold_size_nanodollars`) or remaining positive balance | Serializes on `billing.wallets.reserved_nanos` to prevent parallel overdraft |

Postgres increases `billing.wallets.reserved_nanos` only if the available balance covers the reservation.
If the daemon cannot reach Postgres, it refuses new reservations (`Unconfirmed`).

Runs using your own model key (`self_managed`) skip holds and tranches.
The daemon still records usage and charges for run time.

On shutdown, `billing_settler` releases the replica's unused tranches and processes pending charges.
If the replica crashes, its tranches keep their original expiry time, 30 seconds after issue by default.
Settlement releases the unused credit after expiry.

### When the balance runs out

| Moment | What happens |
|---|---|
| Assignment | `TrancheBiller` cannot reserve a tranche or hold; the turn settles into `exec.messages` with `status = 'failed', failure_reason = 'balance_exhausted'`; the fleet stays `active` |
| Mid-run (`Up::UsageReport`) | Rated spend exhausts the replica's tranche or attempt hold and no replenishment is available; the daemon immediately pushes `Down::Cancel` |
| Async settlement | `billing.settle_usage_events` debits `balance_nanos` (going negative if a single model call exceeded remaining headroom), releases `reserved_nanos`, and sets `exhausted_at` on the first crossing |
| Later grant | The grant repays the debt first; blocked turns are not replayed |

A payer with no wallet row is refused like an empty wallet; its lines are still logged and rolled up with nothing debited.
`agentsfleet usage show` prints `⚠ Out of credits` with the billing page link, then the most recent charges.

A balance-blocked turn is final.
To get the missed work answered, the person sends the message again or re-triggers the source.
A continuation follows only a card's answer, and a balance block has no card.

### The usage report

The dashboard's billing page (`/settings/billing`) reads one report covering the account across its workspaces.
The report reads the single rollup table `billing.usage_daily`, maintained by `billing.settle_usage_events` (counting runs via `attempt_opened` on `billing.usage_events`), never the raw ledger.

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

- **Delayed totals.** Dashboard totals and `fleet.activity_counters` can lag behind acknowledged usage by more than one `settler_interval_ms` (2,000 milliseconds by default).
  If a charge appears only in the ledger, check `agentsfleet_billing_settler_lag_seconds` and look for `billing_settler_tick_failed`.
- **Bounded worst-case overdraft.** Across `R` active daemon replicas, unsettled high-balance spend is bounded by `Σ leased_tranches + Σ credit_holds` plus at most one in-flight model call per active attempt; low-balance accounts (< $10) enforce per-attempt holds so concurrent starts cannot overdraw a low wallet.
- **One fleet can drain the account.** The balance bounds the tenant, not how its fleets share it. A fleet that schedules itself or loops on tools can spend the whole balance.
- **Database outages fail closed on new leases.** New tranche/hold reservations refuse work while Postgres is unreachable instead of issuing unbounded credits.
- **No purchase flow.** Credits arrive only as the starter grant or a manual grant; the schema has no purchase table.
- **Metrics.** Tranche lease/release/exhaustion outcomes increment `agentsfleet_billing_tranche_replenishments_total` and settler batch delay records `agentsfleet_billing_settler_lag_seconds` (`agentsfleet_billing_funds_check_total` is retired).

## Related pages

- [Models and provider keys](./models.md)
- [Runner protocol](./runner_protocol.md): renewal frames and run timing
- [Postgres schemas](./postgres_schemas.md): the `billing` schema
- [Observability](./observability.md): the cost metric families
- [Concurrency](./concurrency.md): the API login role's statement bounds
