---
type: explanation
audience: contributor
verified: 2026-11-25
product_version: 0.90.0
executable: false
---

# Product analytics: the PostHog events and what they may carry

> Read this when you add, rename or read a product event in the daemon, the dashboard or the marketing site. Parent: [`README.md`](./README.md) · Operations telemetry: [observability](./observability.md).

## What it is

PostHog records how people use the product.
Use [observability](./observability.md) to investigate a failed run and [billing](./billing.md) to check charges in Postgres.
Three applications send events to the same PostHog project.

| Producer | Library | Captures | Declared in |
|---|---|---|---|
| `agentsfleetd` | `posthog-rs` | conversions that complete on the server | `af_observability`'s `product` module |
| Dashboard, `ui/packages/app` | `posthog-js` | dashboard actions, autocapture, pageviews, `identify` and `reset` | `ui/packages/app/lib/analytics/events.ts` |
| Marketing site, `ui/packages/website` | `posthog-js` | signup, navigation and interaction clicks | `ui/packages/website/src/analytics/posthog.ts` |

## Why it exists

Browser events get blocked by ad blockers and lost when a tab closes.
So every conversion that completes on the server, such as creating a fleet, is captured by the daemon alone.
Dashboard events add what only the browser sees, stitched to the same person by `identify`.

## How it behaves

### Rules for every event

- **Names** are snake_case, object first, past tense, such as `api_key_minted`.
- **Properties** include identifiers, fixed labels, counts and timings. Only `api_error` accepts a free-text error message. Keep private input, tokens, keys, conversation text, names, pinned memory, full URLs and secrets out of events.
- **Typing.** Dashboard call sites import `EVENTS` and call `captureProductEvent`, whose event parameter is typed `EventName`, so a misspelled event fails the typecheck.
- **Allowlist.** The dashboard's emit path also filters every payload against `EVENT_PROP_KEYS`, so a widened argument cannot add fields.
- **Changes.** Record a change only after it succeeds. A rejected or cancelled change sends no success event.
- **Never blocking.** A capture failure never breaks the action it records.

### Daemon events

The client is optional: with no project key, `Analytics::silent` sends nothing.
With a key, `posthog-rs` flushes every 100 events or 5 s, and a full 10,000-event queue drops new events with one warning.
`capture` returns once the event is queued, so code says `submitted`, never `delivered`.

| Event | Fires when | Properties |
|---|---|---|
| `fleet_created` | the create commits, once per fleet; a replayed create sends nothing | `fleet_id`, `origin` (`cli` for a terminal credential, `api` for an API key, `dashboard` for a browser session) |
| `fleet_access_changed` | a grant is requested, approved, denied or revoked | `fleet_id`, `kind` (`secret` or `integration`), `change` |
| `fleet_completed` | a run's report settles for the first time; a repeated report sends nothing | `workspace_id`, `fleet_id`, `turn_id`, `tokens`, `wall_ms`, `exit_status`, `time_to_first_token_ms`; `$insert_id` is the SHA-256 of `fleet_id`, a zero byte and `turn_id` |
| `server_started`, `worker_started` | the daemon or a worker starts | `port`, or `concurrency` |
| `startup_failed` | boot fails | `command`, `reason`, `error_code` |
| `workspace_created` | a workspace is created | `workspace_id`, `tenant_id`, `request_id` |
| `auth_login_completed`, `auth_rejected` | sign-in succeeds, or a token is refused | `session_id` or `reason`, and `request_id` |
| `api_error` | a request fails | `error_code`, `message`, `workspace_id`, `request_id` |
| `invite_email_sent`, `invite_email_failed`, `invite_email_unconfigured` | an invite email is sent, fails, or has no mail service | `tenant_id`, `invite_id`, `attempt` |

The daemon attributes `fleet_completed` to the workspace and sends it even when the run failed.
Read `exit_status` for the run's outcome.
For work that spans several runs, check the [task's state](./durable_tasks.md) to see whether the fleet finished.

Scheduler activity, logs, spans, heartbeats, renewals and activity frames stay out of PostHog.
For a trigger change, look for `trigger_changed` in the [operator logs](./observability.md#the-chat-paths-signals).

### Dashboard events

`EVENTS` in `events.ts` is the list, and it grows with the dashboard; read it rather than a copy.
It covers workspaces, API keys, models and provider keys, secrets, fleets, fleet memory, integrations, approvals and the error boundary (`dashboard_error_shown`).
The browser adds its pathname to each event and never captures query strings or fragments.

`AnalyticsBootstrap` supplies the signed-in Clerk identity and the current route to `lib/analytics/posthog.ts`.
The PostHog software development kit (SDK) loads after an idle delay, and its loaded callback sets the identity before any buffered event is released.
Authentication routes and sensitive destinations are excluded from capture.

`AnalyticsIdentityGate` records which person owns buffered events, and a different person discards the buffer.
A `uz_analytics_identified` mark in local storage detects a previous identity after a hard navigation, and sign-out resets it.
`setAnalyticsContext`, called from `ShellControls`, binds the active workspace with `group("workspace", …)` and sets `workspace_count` and `workspace_plan`.

### Website events

The site sends two explicit click events. Each names the control in `source`.
`ui/packages/website/src/analytics/posthog.ts` declares the events, and the call sites of `linkTracking` and the `track*` helpers under `ui/packages/website/src` declare each `source`.

| Event | Fires when |
|---|---|
| `signup_started` | A click on a waitlist link. |
| `navigation_clicked` | A click on a tracked navigation link. |

All four **Try agentsfleet** links on the home page send `signup_started`.
Group clicks by `source` to compare `header_signup`, `hero_signup`, `release_demo_signup` and `closing_signup`.
Count each explicit click once and exclude the matching autocapture event.

On `/agents`, `agent_guide_signup` records a click on the link a teammate can use to request access. It cannot tell whether an agent shared that link.

Each event carries its `source`, `surface`, a fixed `target` or `mode`, and the pathname.
A `before_send` filter strips URL, referrer, campaign, element and person-property data after PostHog enriches the event.
Feature-flag and remote-configuration requests are off, because they bypass that filter and can carry the first URL.

The site reads `VITE_POSTHOG_KEY` and `VITE_POSTHOG_HOST`, mapped to the app's projects by `playbooks/founding/01_bootstrap/02_vercel_env.sh`.
`VITE_WAITLIST_URL` overrides the waitlist, `https://accounts.agentsfleet.net/waitlist` by default.

## Limits

- **What a click proves.** The site cannot see whether someone submits the hosted form. Use confirmed submissions from the form provider to count early-access requests. The daemon's `agentsfleet_signup_bootstrapped_total` counts new personal accounts, a separate step.
- **One free-text property.** `api_error` carries the error's `message`, so an error sentence must never hold private input.
- **Local storage is half the identity.** Clearing local storage while keeping cookies can leave a PostHog identity without the `uz_analytics_identified` mark.

## Related pages

- [Observability](./observability.md): logs, traces and metrics
- [Web app](./web_app.md): the dashboard that sends client events
- [Billing](./billing.md): money, which never rides an event
