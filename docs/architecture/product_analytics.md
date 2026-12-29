---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# What PostHog events measure

Use `signup_started` to count clicks on the signup link.
For new personal accounts, use the daemon counter `agentsfleet_signup_bootstrapped_total`.
A click alone cannot tell you whether someone finished signing up.

## What it is

The daemon, dashboard and website send product events to one PostHog project.
Use [observability](./observability.md) to investigate a failed run and [billing](./billing.md) to check charges in Postgres.

| Producer | Library | Captures | Declared in |
|---|---|---|---|
| `agentsfleetd` | `posthog-rs` | actions that finish on the server, such as fleet creation | the `product` module in `af_observability` |
| Dashboard, `ui/packages/app` | `posthog-js` | dashboard actions, autocapture, pageviews, `identify` and `reset` | `ui/packages/app/lib/analytics/events.ts` |
| Public Orbit game | `posthog-js` | anonymous visits, first serves and finished games | `ui/packages/app/lib/analytics/events.ts` |
| Website, `ui/packages/website` | `posthog-js` | signup, navigation and interaction clicks | `ui/packages/website/src/analytics/posthog.ts` |

## Why it exists

Ad blockers can stop browser events, and closing a tab can lose them.
Use the daemon’s `fleet_created` event to count successful fleet creations.
The dashboard uses `identify` to link browser actions to the same person.

## How it behaves

### Rules for every event

- Name each event in snake_case. Put the object first and use a past-tense verb, as in `api_key_minted`.
- Send identifiers, fixed labels, counts and timings. Only `api_error` accepts a free-text error message. Keep private input, tokens, keys, conversation text, names, pinned memory, full URLs and secrets out of events.
- Use `EVENTS` and `captureProductEvent` in the dashboard. Only the [setup alert](#when-workspace-setup-stalls) needs a separate receipt.
- The dashboard sends only properties listed in `EVENT_PROP_KEYS`, even if a caller passes extra fields.
- Record a change only after it succeeds. A rejected or canceled change sends no success event.
- Let the action finish even if PostHog fails to record it.

### Daemon events

Without a project key, the daemon uses `Analytics::silent` and sends nothing.
With a key, `posthog-rs` sends a batch every 100 events or 5 seconds.
When the queue reaches 10,000 events, the client logs one warning and drops new events.

`capture` returns as soon as the client queues the event.
Log the event as `submitted`. A `delivered` label would imply that PostHog confirmed receipt.

| Event | Fires when | Properties |
|---|---|---|
| `fleet_created` | The daemon saves a new fleet. Retrying the same creation sends no second event. | `fleet_id`, `origin` (`cli` for a terminal credential, `api` for an API key, `dashboard` for a browser session) |
| `fleet_access_changed` | A fleet requests restoration, a person restricts access or someone decides a request | `fleet_id`, `kind` (`secret`, `app` or `mcp`), `change` (`requested`, `approved`, `denied` or `revoked`) |
| `fleet_completed` | The daemon settles a run's first report. Repeated reports send no event. | `workspace_id`, `fleet_id`, `turn_id`, `tokens`, `wall_ms`, `exit_status`, `time_to_first_token_ms`. The daemon computes `$insert_id` as the SHA-256 hash of `fleet_id`, a zero byte and `turn_id`. |
| `server_started`, `worker_started` | the daemon or a worker starts | `port`, or `concurrency` |
| `startup_failed` | boot fails | `command`, `reason`, `error_code` |
| `workspace_created` | a workspace is created | `workspace_id`, `tenant_id`, `request_id` |
| `auth_login_completed`, `auth_rejected` | sign-in succeeds, or a token is refused | `session_id` or `reason`, and `request_id` |
| `api_error` | a request fails | `error_code`, `message`, `workspace_id`, `request_id` |
| `invite_email_sent`, `invite_email_failed`, `invite_email_unconfigured` | an invite email is sent, fails, or has no mail service | `tenant_id`, `invite_id`, `attempt` |

The daemon attributes `fleet_completed` to the workspace and sends it even when the run failed.
Read `exit_status` for the run's outcome.
For work that spans several runs, check the [task's state](./durable_tasks.md) to see whether the fleet finished.

Scheduler activity, logs, spans, heartbeats and activity frames stay out of PostHog.
For a trigger change, look for `trigger_changed` in the [operator logs](./observability.md#the-chat-paths-signals).

### Dashboard events

[`EVENTS`](../../ui/packages/app/lib/analytics/events.ts) covers workspaces, API keys, models, provider keys, secrets, fleets, fleet memory, apps, approvals and dashboard errors (`dashboard_error_shown`).
`captureProductEvent` adds the pathname and omits query strings and fragments. The setup alert skips this queue and sends no path.

`AnalyticsBootstrap` passes the signed-in Clerk identity and current route to `lib/analytics/posthog.ts`.
The dashboard waits for idle time before loading the PostHog software development kit (SDK).
The SDK sets the identity before sending queued events.

The dashboard skips sign-in routes and other sensitive pages.
`AnalyticsIdentityGate` tracks who owns the queued events and discards them if another person signs in.
After a full page load, the dashboard checks local storage for `uz_analytics_identified` to detect a previous identity.

Signing out clears that marker.
`ShellControls` calls `setAnalyticsContext` to group events by active workspace with `group("workspace", …)`.
It also sets `workspace_count` and `workspace_plan`.

### When someone copies AI app setup instructions

The dashboard sends `ai_app_setup_used` after a successful copy.
Its only event field is `app`, one of `claude`, `claude_code`, `grok_build`, `chatgpt`, `vscode` or `other`.

The general setup prompt uses `other`. A clipboard refusal sends nothing.

The outgoing event drops SDK identity, workspace, session and URL fields and uses a new anonymous ID for each copy.
The event measures setup attempts. It cannot establish that an app has access.

### When workspace setup stalls

Watch `workspace_setup_stalled` for signups that still lack a tenant claim after 90 seconds.
The dashboard sends `wait_ms` and uses the Clerk user ID as PostHog’s `distinct_id`. The primary email, when available, belongs to the person profile.

For page errors, filter `dashboard_error_shown` by `surface` (`entry` or `dashboard`). The first failure has `attempt: 0`. After three quick retries, `attempt: 3` marks the first slow retry.

The [setup alert](../../ui/packages/app/lib/analytics/setup-alert.ts) uses [PostHog Capture v1](https://posthog.com/docs/api/capture-v1) to check the receipt for this one event.
Retries keep the same event and request IDs. An opt-out, a missing address or an unconfirmed report leaves the ordinary retry message in place.

The email notice requires a successful receipt and a contact address for the current account.

The support fleet handles the follow-up. Before enabling the notice in a deployment, check that the project token points to the project the fleet watches. PostHog can return `ok` for an unknown token.

Verify the account in Clerk and check whether setup still needs repair. Browser events alone cannot authorize account changes.

Group repeated reports by Clerk user ID. After confirming workspace access, email the verified address once.

### How many people opened Orbit?

In PostHog Trends, select `orbit_opened`.
Use **Total count** for visits and **Unique users** for an estimate of visitors.
Break down by `source` to compare **Play Orbit** in the account menu (`account_menu`) with unmarked links and reloads (`direct`).

| Event | When it counts | Properties |
|---|---|---|
| `orbit_opened` | Once per page load. Playing again on the same page keeps the same visit. | `source` |
| `orbit_started` | The first serve of each game. Serving after a miss keeps the same game. | `source` |
| `orbit_completed` | The player loses the last life. Quitting or restarting early skips this event. | `source`, final `score`, elapsed `duration_ms` since the first serve, including pauses |

Orbit uses a separate anonymous ID in local storage.
Switching browsers or clearing storage can count someone twice.
The source describes the link and says nothing about sign-in status.

The app builds the standalone script with the dashboard's public PostHog settings.
Without a project key, it builds an empty script.
The offline game and the design reference send no Orbit events.

### Website events

The [website event definitions](../../ui/packages/website/src/analytics/posthog.ts) distinguish signup clicks from navigation.
To find the control behind a `source` value, search `ui/packages/website/src` for `linkTracking` or the `track*` helpers.

| Event | Fires when |
|---|---|
| `signup_started` | A click on a waitlist link. |
| `navigation_clicked` | A click on a tracked navigation link. |

All four **Try agentsfleet** links on the home page send `signup_started`.
Group clicks by `source` to compare `header_signup`, `hero_signup`, `release_demo_signup` and `closing_signup`.
Count each explicit click once and exclude the matching autocapture event.

On `/agents`, `agent_guide_signup` counts clicks on the access link for teammates.
The event cannot tell you whether an agent shared the link.

Each event includes `source`, `surface`, a fixed `target` or `mode`, and the pathname.
After PostHog adds properties, `before_send` removes URL, referrer, campaign, element and person data.
The site disables feature flag and remote configuration requests because they bypass the filter and can expose the first URL.

The site reads `VITE_POSTHOG_KEY` and `VITE_POSTHOG_HOST`.
`playbooks/founding/01_bootstrap/02_vercel_env.sh` maps these values to the app's PostHog projects.
Set `VITE_WAITLIST_URL` to change the default waitlist address, `https://accounts.agentsfleet.net/waitlist`.

## Limits

- **Waitlist submissions.** Count confirmed submissions at the form provider. The website sees only the click.
- **One free-text property.** `api_error` carries the error's `message`, so an error sentence must never hold private input.
- **Identity after clearing storage.** Clearing local storage while keeping cookies can leave a PostHog identity without the `uz_analytics_identified` marker.

## Related pages

- [Observability](./observability.md) covers logs, traces and metrics.
- [Web app](./web_app.md) explains how the dashboard works.
- [Billing](./billing.md) explains how the daemon records charges.
