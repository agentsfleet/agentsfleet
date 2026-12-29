---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# How the daemon charges a fleet run

The daemon can accept a message with `202 Accepted` and later refuse to start the run.
[Check why the turn failed](#when-the-balance-runs-out) or [trace a charge](#the-usage-report).

## What it is

The account that owns the workspace pays for its fleets from one wallet in `billing.wallets`.
The signed 64-bit `balance_nanos` records credit or debt in billionths of a US dollar (nanos).
One dollar equals 1,000,000,000 nanos.

| Question | Answer | Source |
|---|---|---|
| What does a new account get? | A one-time credit of 25 US dollars | `STARTER_CREDIT_NANOS` in `afd_tenant` |
| Who sets token prices? | The platform stores dated rates for each model. If you supply the key, your provider charges you for tokens. | `model.platform_model_prices`, `afd_billing::price` |
| How much does run time cost? | 100,000 nanos per second with either key | `RUN_NANOS_PER_SEC` in `afd_billing` |
| Can one fleet spend the balance? | Yes. All fleets in the account share it. | `afd_fleet/src/run/start_check/gates.rs` |

## Why it exists

Several fleets can spend from the same wallet at once.
A start check reserves no credit, so two runs may both start against the same balance.
Each new usage event updates the balance and report totals in the same database transaction.

## How it behaves

### How a run is charged

For a platform key, the daemon checks whether the wallet covers 100 input tokens and 100 output tokens at the model's current rates.
The minimum is one nano, even when the model has no price.
See `afd_billing/src/rates.rs` and [the token counts](./config_reference.md) (`BL01`).

Runs with a self-managed key skip this check at assignment and renewal.
[Durable task decisions](./durable_tasks.md) have a separate credit check.

```text
Runner                    Daemon                        Postgres
  |-- Up::UsageReport ----->|                              |
  |                         |-- insert new usage lines --->|
  |                         |<-- commit charges and totals-|
  |                         |-- check remaining funds ---->|
  |<-- Down::UsageAck ------|                              |
  |<-- Down::Cancel --------|  if funds fall short         |
```

The runner sends one usage line per provider request.
Each report identifies the attempt, its fencing token and the highest sequence number in the batch.
A successful acknowledgment returns `recorded_through`, the last sequence number the daemon saved.

The daemon measures run time when the runner reports completion or the daemon closes a lost host connection.
The heartbeat deadline bounds the latter charge.
The daemon records the billing time in `billed_at`.

Each event has a kind (`model`, `runtime` or `decision`).
Postgres enforces `UNIQUE (run_id, kind, seq)` on the append-only `billing.usage_events` table.
On replay, `ON CONFLICT DO NOTHING` excludes duplicate rows from the trigger's `inserted` set, so the account pays once.

Selecting **Stop** requests cancellation.
The account still pays for provider work that already started.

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

`LedgerBiller` implements `afd_billing::biller::Biller` for the daemon's spending checks.
After each insert, the Postgres trigger `billing.usage_events_settle()` processes the new rows in this order.

1. Add the charges and counts to `billing.usage_daily`.
2. Update `fleet.activity_counters`. Only a missing counter needs an insert, so routine updates avoid locking `fleet.fleets`.
3. Lock wallets in `tenant_id` order and subtract each account's charges. The trigger acquires no further table locks.

This order reduces the risk of deadlocks with concurrent deletions.
See the [concurrent billing test](../../rustd/crates/daemon/afd_billing/tests/test_integration_direct_billing/concurrency.rs).

### When the balance runs out

A missing wallet and an unreadable wallet have different outcomes for platform runs.

| Check | Missing wallet or insufficient credit | Balance lookup fails |
|---|---|---|
| Assignment | The turn fails with `balance_exhausted`. The fleet stays active. | The daemon logs `run_balance_unavailable` and leaves the turn queued for the next assignment attempt. |
| Renewal or check after a usage report | The daemon refuses renewal. After a usage report, it sends `Down::Cancel`. | The daemon logs `renew_gate_unreadable_admitted` and lets the run continue. |

The daemon records completed requests before checking the remaining credit.
A large request or concurrent runs can take the wallet below zero.
The trigger sets `exhausted_at` when a debit leaves zero or less.

A grant repays any debt first.
Once the wallet covers the next run, send the message again or repeat the event.
Adding credit never replays failed turns.

Use `agentsfleet usage show` to see recent charges. At zero or below, the command prints `⚠ Out of credits` and the billing link.
If the wallet row is missing, usage still counts toward totals, but the trigger has no wallet to debit.

### The usage report

The dashboard's billing page (`/settings/billing`) reads one report covering the account across its workspaces.
The report reads `billing.usage_daily`.
Each row groups charges, token counts, run time and run counts by account, fleet, model and day in Coordinated Universal Time (UTC).

Each event counts toward the day the daemon recorded it.
The `run_opened` flag counts the run once, even when it spans midnight.
Each event retains the fleet name at the time of the charge.

Daily rows have no foreign keys, so they survive deletion of a fleet or account.
You can rebuild them from `billing.usage_events`.

The four `billing:read` routes in `public/openapi.json` serve different purposes.

- Use `GET /v1/tenants/me/billing` to check the account balance.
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

- The account has no per-fleet spending limit. A scheduled fleet can spend the entire balance.
- Credits come from the starter grant or a manual grant. The service has no purchase flow.

## Related pages

- [Models and provider keys](./models.md)
- [Runner messages and timing](./runner_protocol.md)
- [Billing tables](./postgres_schemas.md#billing)
- [Cost metrics](./observability.md)
- [Database statement timeouts](./concurrency.md)
