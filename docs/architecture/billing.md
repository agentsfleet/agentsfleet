---
type: explanation
audience: contributor
verified: 2026-12-09
product_version: 0.99.0
executable: false
---

# Billing: how an account pays for its fleets' runs

> A build can return `202 Accepted` and still fail for lack of credit.
> [Check the turn's failure reason](#when-the-balance-runs-out) or [trace a charge](#the-usage-report).
> See the [architecture index](./README.md) for related topics.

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

When you choose **Stop**, the daemon marks the attempt and asks the runner to end it.
The provider may already have started work.
The daemon still records and charges for usage up to that point.

### How a line is priced

To check a charge, find the model, request time and token counts on its usage event.
`afd_billing::price::Rater` reads the model's `PriceBook` and returns a `RatedLine` with the charge and any tokens it couldn't price.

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

### Credit tranches, per-attempt holds, and fail-closed authorization

A replica can reserve credit for several runs at once.
As the account's available balance falls, it reserves smaller amounts, then switches to a separate hold for each attempt.
This prevents two concurrent builds from reserving the same remaining credit.

`TrancheBiller` implements `afd_billing::biller::Biller`.
The daemon shares it as `Arc<dyn Biller>`.
Set the thresholds with the `*_nanodollars` keys in [`[billing]`](./config_reference.md#billing).

| Available balance (`balance_nanos - reserved_nanos`) | Mechanism | Default size | Contention profile |
|---|---|---|---|
| At least $100 (`tranche_high_threshold_nanodollars`) | Each replica leases credit in `billing.credit_tranches` for 30 seconds by default | $5 (`tranche_high_size_nanodollars`) | One wallet update per $5 refill |
| $10 to under $100 (`tranche_mid_threshold_nanodollars`) | Each replica leases credit in `billing.credit_tranches` for 30 seconds by default | $1 (`tranche_mid_size_nanodollars`) | One wallet update per $1 refill |
| Under $10 | Each attempt reserves a row in `billing.credit_holds` | $0.25 (`credit_hold_size_nanodollars`), raised to the required minimum and capped by available credit | Each reservation locks the wallet and checks available credit |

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
| Assignment | If the reservation fails for lack of credit, the daemon records `status = 'failed'` and `failure_reason = 'balance_exhausted'` in `exec.messages`. The fleet stays `active`. |
| During a run (`Up::UsageReport`) | If the run spends its reserved credit and cannot get more, the daemon immediately sends `Down::Cancel`. |
| Settlement | `billing.settle_usage_events` deducts the charge and releases reserved credit. It sets `exhausted_at` when the balance first reaches zero or falls below it. |
| Later grant | The grant pays off any debt first. Failed turns stay closed. |

After adding credit, send the message again or repeat the event that triggered the build.
A turn that ran out of credit has no approval card to answer, so it cannot resume that way.

`agentsfleet usage show` prints `⚠ Out of credits`, a link to the billing page and the most recent charges.
A missing wallet blocks reservations just like an empty wallet.
The daemon still records usage and includes it in totals, but it has no wallet to debit.

### The usage report

The dashboard at `/settings/billing` shows settled charges across all workspaces in the account.
The report reads `billing.usage_daily`, which `billing.settle_usage_events` updates in batches.

| Table | One row per |
|---|---|
| `billing.usage_daily` | Each tenant, day in Coordinated Universal Time (UTC), fleet and model. The row holds charges, token counts, run time, line count and run count. |

An event belongs to the UTC day the daemon created it.
A run counts once, on the UTC day of its first `attempt_opened` event.
A build that spans midnight can therefore add charges on two days while counting as a run on just one.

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

- **Delayed totals.** Dashboard totals and `fleet.activity_counters` can lag behind acknowledged usage by more than one `settler_interval_ms` (2,000 milliseconds by default).
  If a charge appears only in the ledger, check `agentsfleet_billing_settler_lag_seconds` and look for `billing_settler_tick_failed`.
- **Overdraft.** Add up the leased tranches and holds across all replicas to estimate unsettled spending.
  Allow for one more model call already in progress per active attempt.
- **Shared credit.** One fleet can spend the account's entire balance through scheduled runs or repeated tool calls.
- **Database outages.** The daemon refuses new credit reservations while Postgres is unreachable.
- **Grants.** Accounts receive starter or manual grants. The database has no purchase table.
- **Metrics.** `agentsfleet_billing_tranche_replenishments_total` counts leases, releases and credit exhaustion, while `agentsfleet_billing_settler_lag_seconds` measures settlement delay.
  The daemon no longer reports `agentsfleet_billing_funds_check_total`.
## Related pages

- [Models and provider keys](./models.md)
- [Runner messages and timing](./runner_protocol.md)
- [Billing tables](./postgres_schemas.md#billing)
- [Cost metrics](./observability.md)
- [Database statement timeouts](./concurrency.md)
