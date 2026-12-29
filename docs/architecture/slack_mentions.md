---
type: explanation
audience: contributor
verified: 2026-12-29
executable: false
---

# Slack mentions

A Slack mention can start one fleet turn and send its answer back to the same thread.
For setup, see [Connect Slack](https://docs.agentsfleet.net/fleets/slack).

## What it is

Suppose the [`envoy` fleet](../../tests/fixtures/fleets/envoy.json) subscribes to your channel.
In `@bot envoy, why did the build fail?`, the bot mention identifies the app and `envoy` identifies the fleet.

| Question | Answer |
|---|---|
| How does a fleet subscribe? | Ask the fleet to watch a channel. It calls `trigger_add` to save a `mention` trigger for that channel ([triggers](user_flow.md#wakes-on)). |
| Which fleet gets a mention? | Name a fleet after the bot. For an unnamed request, the daemon [checks eligible fleets](#how-a-mention-is-routed). |
| What if no active fleet can answer? | The daemon returns `channel_not_configured` for an unconfigured channel without starting a model call. |
| What about private channels and direct messages? | Private threads (`G...`) require `groups:history`. Direct messages (`message.im` on `D...`) can reach active fleets across the account. |
| Who posts the answer? | The daemon uses the account’s bot token. The fleet never holds a Slack credential. |
| What scopes does the app ask for? | The `scopes` of the `slack` entry in [`apps.json`](../../playbooks/operations/apps/apps.json) |
| Who can answer an approval in Slack? | The daemon checks `app.person_links` before accepting a button click. The Slack user must link to a current workspace member. |
| How does the daemon recognize a retry? | Slack repeats the same signed identifiers. The daemon uses `<team_id>:<event_id>` as the turn key. |

## Why it exists

A fleet can use [memory](memory.md) from earlier mentions because it stays subscribed across threads.
One bot serves every fleet, so the first word after the bot can tell the daemon which fleet you want.

## How it behaves

### Three things a channel needs

| | Slack app | Notice owner | Subscription |
|---|---|---|---|
| What it is | The account’s Slack credential and link to a Slack team | The fleet the daemon uses to send fixed notices | A fleet's `mention` trigger row |
| Where it lives | Vault handle and `app.connections` | The existing `app.channels` row | `fleet.triggers` with kind `mention`, source `slack` and one channel ID |
| Who creates it | An account owner selects **Connect** | The daemon picks the oldest eligible fleet on the first notice | The fleet calls `trigger_add`. You can remove it under **Wakes on**. |
| What it proves | The account has a Slack connection | The fleet can carry notices. That alone gives it no right to start a turn or call a model. | The fleet can receive mentions in this channel |

The daemon looks up the channel by ID, so you can rename it without changing the subscription.

### How a mention is routed

```text
Person           Slack                 agentsfleetd                         Postgres
  |-- @bot ... -->|                         |                                   |
  |               |-- signed app_mention -->|                                   |
  |               |                         | check signature, 5-minute window  |
  |               |                         | drop edits, own posts and replays |
  |               |                         |-- team_id -> app.connections ---->|
  |               |                         |<-------------- tenant_id ---------|
  |               |                         |-- channel's mention rows -------->|
  |               |                         | match the leading name            |
  |               |                         | re-read the thread (1.5 s)        |
  |               |                         |-- one chat turn ----------------->|
  |               |<-------- 200 -----------|                                   |
```

The daemon records the mention as a `chat` turn with producer `SlackMention`.
If the thread read times out, the fleet gets the pages that arrived and a warning about missing messages.

The daemon ignores posts with a Slack `subtype`, including edits, joins, classic bot posts and webhook posts.
It also skips mentions without a user and replies from its own bot.

If the Slack connection lacks the bot user ID, the daemon cannot recognize its own replies.
It drops mentions for that installation and logs `slack_mention_bot_user_unknown`.
Reconnect Slack to restore routing.

A channel mention or direct message with `bot_id` and a real user can still wake a fleet.
Alert apps and apps using a person's own token can send these posts.

The Slack team identifies an account through `app.connections`.
The daemon looks for [channel subscribers](../../rustd/crates/daemon/afd_ingress/src/sql/select_mention_candidates.sql) across that account’s workspaces, excluding fleets restricted from Slack.

For a channel with no active subscriber, the daemon adds [all active fleets with Slack access](../../rustd/crates/daemon/afd_ingress/src/sql/select_workspace_active_fleets.sql) in the account.
Direct messages use that same list without checking subscriptions.

The daemon matches the first word after the bot to a fleet name, ignoring case and a trailing `:` or `,`.
If no name matches, the daemon counts the active candidates.

| Channel state | Outcome |
|---|---|
| No active candidate and no matching name | `Unconfigured` returns `channel_not_configured` without creating a fleet or calling a model |
| One name matches and the fleet can run | `Addressed` sends the turn to that fleet |
| The named fleet is archived | `Archived` sends a notice without calling a model |
| Several names match when the daemon ignores case | `Ambiguous` sends a notice without choosing a fleet |
| No matching name, one active candidate | `Sole` sends the turn to that fleet |
| No matching name, several active candidates | `Choose` asks which fleet should answer |

The [route](../../rustd/crates/daemon/afd_ingress/src/slack/route.rs) matches names, and the [mention handler](../../rustd/crates/daemon/afd_api_ingress/src/handler/mention/mod.rs) creates the turn.

A notice uses fixed text and follows the same delivery path as an answer.
The daemon looks up the notice owner in `app.channels`.

If no owner exists, the daemon chooses the oldest active candidate.
An archived owner cannot carry notices, and a restricted owner needs an eligible replacement.

If no fleet can carry the notice, the daemon drops it with `no_active_notice_carrier`.

### What the fleet is told

The daemon removes the leading bot mention and any addressed fleet name, then saves the request as `human_message`.
It releases its Postgres connection before reading the thread with `conversations.replies`.
The 1.5-second deadline covers all pages.

The turn's `message` starts with the request and includes the other thread messages as untrusted data.
The daemon includes text from attachments and blocks, such as a link to the failed build.
If the read fails, the fleet gets the request and the reason the thread was unavailable.

To start or steer a [durable task](durable_tasks.md), link your Slack account to a current workspace member.
The daemon checks the sender's identity (`slack:<team_id>:<user>`) and takes task instructions only from `human_message`.
The fleet keeps its existing access restrictions, memory and network settings.

### How the answer comes back

The turn stores `slack` as the provider and `{team_id, channel_id, thread_ts}` as the reply address.
`thread_ts` identifies the original thread or the mention itself if it started the thread.
If the run asks a question or requests access, the resumed turn keeps that address.

When the run reports, the report transaction writes one `loops.done_app_turns` row for that destination.
The outbound worker posts it with `chat.postMessage`, under a 5 s deadline ([outbound deliveries](data_flow.md#outbound-deliveries)).
A failed run with no answer, or a turn refused before it ran, owes the thread one fixed notice instead.

A run can post interim lines before its answer through `POST /v1/runners/me/runs/{run_id}/messages`.
The run uses the call number to recognize retries of the same line.
The daemon posts literal text and escapes `&`, `<` and `>` as Slack entities.

Slack offers no retry key for `chat.postMessage`, so the daemon marks each post in Slack's message metadata.
For an interim line, the marker is `agentsfleet_interim` with `{run_id, line}`.

If the worker cannot confirm an earlier delivery, it spends up to 3 seconds checking the thread.
It skips the post only if it finds its own bot's marker for that answer.
If Slack cannot return the thread, the worker posts again.

## Limits

- Slack retries create at most one turn or notice per event. If Slack loses the response and the worker cannot check the thread, the same answer can appear twice.
- Invite the bot to private channels (`G...`) so it can use `groups:history`. If the thread read fails, the fleet still receives the mention without the thread history.
- A connected Slack card confirms a saved credential. Check the live token, event subscription and channel setup separately.
- The worker stops trying a destination after a permanent refusal or when it runs out of delivery attempts.
- The daemon sets no limit on the number or length of interim lines. If Slack refuses a line, the run sees it as undelivered.
- Each mention reaches at most one fleet in the connected account.
- An app posting as a real user can wake a fleet. The daemon drops its own replies and skips mentions when it lacks the bot user ID.
- The model sees outside content in alerts. Workspace access restrictions, the repair-branch write rule and the fleet's network policy still limit the run.
- Repeated app mentions can start paid runs until the workspace runs out of credit.
- The daemon accepts approval clicks only when `app.person_links` links the Slack user to a current workspace member. A click whose payload names no Slack team or no Slack user is refused.

## Related pages

- [Apps](apps.md) explains how to connect Slack and where to find the signing secret.
- [Fleets](user_flow.md) explains how a fleet adds a `mention` row and reaches other fleets by name.
- [Data flow](data_flow.md) follows an event from receipt to reply.
- [Memory](memory.md) describes what a subscribed fleet keeps across threads.
