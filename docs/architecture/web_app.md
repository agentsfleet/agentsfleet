---
type: explanation
audience: contributor
verified: 2026-12-23
executable: false
---

# Web app: how the dashboard is built

> When you add a dashboard feature, decide where the server reads data and which parts need browser interaction.
> Find related services in [`README.md`](./README.md) and dashboard routes in [API resources](./api_resources.md).

## What it is

The dashboard uses the Next.js App Router in `ui/packages/app`.
Server Components and Server-Sent Events (SSE) handlers resolve tokens on the server.

Canonical dashboard origins call eleven declared `agentsfleetd` routes directly over Cross-Origin Resource Sharing (CORS) via `lib/auth/browser-api.ts`.
These include `WorkspaceRoute::Fleets` for direct fleet creation and direct HTTP/3 SSE on `FleetRoute::TurnsStream`.

All dashboard components stay free of bearer tokens, enforced by `app-client-credential.yml`.
Each fleet has one conversation, which starts when you send your first message on **New fleet**.

| Fact | Value | Where |
|---|---|---|
| Framework | Next.js App Router, React and Turbopack with pinned versions | `package.json` |
| Compiler | The React Compiler only compiles components you annotate | `next.config.ts` |
| Sign-in | Clerk runs `auth()` on the server | `lib/auth/**` |
| Backend address | The app throws an error if `NEXT_PUBLIC_API_URL` is missing | `requireApiOrigin()` in `lib/api/client.ts` |
| Live chat transport | direct `fetch` SSE over CORS on canonical origins (`FleetRoute::TurnsStream`); `/live/v1/workspaces/{workspaceId}/…` fallback elsewhere | `lib/streaming/chat-connection.ts`, `lib/auth/browser-api.ts`, `app/live/` |
| Generic proxy | `/backend/:path*` rewrite to the API | `next.config.ts` |
| Stream lifetime | Renew the stream after 240 seconds. No other clock ends it. | `StreamLifetime` in `lib/api/stream-lifetime.ts` |
| Chat library | `@assistant-ui/react`, pinned exactly and patched; `@assistant-ui/store`, pinned by an override | `package.json` and the root `package.json` |

```text
┌────────────────────── SERVER ──────────────────────┐
│  layouts · pages · server reads · Server Actions   │  ← tokens, fetches, secrets
│  /live route handlers · Suspense boundaries        │
└──────────────────────────┬─────────────────────────┘
                           │  props: plain data only
┌──────────────────────────▼───── CLIENT (leaves) ───┐
│  RecentFleetList · SecretsList · menus · composer  │  ← useTransition, useOptimistic,
│  no tokens in UI; direct CORS via lib/auth/ only   │     subscriptions
└────────────────────────────────────────────────────┘
```

## Why it exists

Short-lived Clerk JSON Web Token (JWT) reads stay isolated inside `AuthSessionKeeper` and `lib/auth/browser-api.ts`.
`agentsfleetd` enables strict single-origin CORS with no cookies on only eleven browser-called routes, while `app-client-credential.yml` blocks token access elsewhere.

This design removes the extra Next.js server hop for interactive mutations, steers and multipart file uploads up to 20 MiB per file.
Client bundles stay small, and server-side rendering (SSR) frames appear while data loads.

Non-canonical origins (`localhost`, preview deployments) fall back synchronously to same-origin Server Actions and `/live/v1/...` for text-only requests.
Browser requests carrying files use only the direct API path and never fall back to the `/live` proxy.

## How it behaves

### Five rules

| Rule | What it means |
|---|---|
| Fetch data on the server | Call the backend from a Server Component, Server Action or authenticated route handler. Get the token from `auth()`. |
| Keep `"use client"` local | Mark the smallest interactive component, such as a button, form or menu. |
| Show navigation first | Wrap each section that loads data in `Suspense` with the shared `RouteLoading` indicator. The header and navigation appear immediately. |
| Show predictable changes immediately | Use a Server Action. Add `useOptimistic` when you know the result before the server confirms it. |
| Reserve `useEffect` for subscriptions | Use effects for streams, timers and observers. Avoid fetching data on mount. |

Each server fetch makes one attempt.
Pass a signal if the caller needs a deadline.
A failed send returns an error to the caller, who can [resend the message](#sending-and-reconnecting).

Sections under `Suspense` handle read errors without rejecting the request.
The dashboard offers a retry so you can tell a failed read from an empty list.

### When a Clerk session outlives the account

The dashboard checks `GET /v1/tenants/me/workspaces` when you arrive.
If the local user was deleted, the API rejects the credential with [`401 UZ-AUTH-002`](https://docs.agentsfleet.net/api-reference/error-codes#UZ-AUTH-002).
When the token already names a tenant, the dashboard signs out that Clerk session and opens `/sign-in`.

If you switched accounts in another tab, the dashboard reloads with the new session.
Signing in again cannot recreate the deleted account.
New users waiting for their tenant claim stay on the setup screen.

Losing all memberships returns [`403 UZ-AUTH-001`](https://docs.agentsfleet.net/api-reference/error-codes#UZ-AUTH-001) and keeps you signed in.
Ask an owner to invite you back.
Owners with no workspaces get an empty list and can create a workspace.

Even operators with [`workspace:any`](../AUTH.md#platform-crossing) need a local user to open a workspace.
This rule covers browser sessions, terminal credentials and API keys.

### How the browser reaches the API

The `/live` handlers serve text-only fleet messages, turns, turn streams and task reads.
They attach the session token to each backend request, limit request bodies and check the origin of writes.

File sends bypass `/live` and post one multipart `FormData` request directly to `POST …/fleets` or `POST …/messages` over CORS.
The separate `/backend` rewrite cannot bypass these checks.

`app/oauth/consent/page.tsx` and `app/oauth/device/page.tsx` render Clerk's OAuth 2.0 consent and RFC 8628 device verification inside the `agentsfleet` facade. They use `@clerk/nextjs`'s `useOAuthConsent` and `useOAuthDeviceVerification` hooks with zero client-side bearer tokens or custom cryptography ([`../AUTH.md`](../AUTH.md)).

The workspace owner's account supplies the models and billing details.
Members can take only the actions their permissions allow.
[API resources](./api_resources.md) lists the permissions for each route.

### Use a fleet from an AI app

The dashboard reads `/api/ai-apps` once on mount, outside rendering and the server action queue.
Navigation cancels the read when the shell unmounts.
The route reads the API origin's public `/.well-known/oauth-protected-resource` without credentials.

Only a valid HTTPS `resource` ending in the exact path `/mcp` enables setup.
A missing document hides the controls. Other failures emit `mcp_address_unreadable` with only `malformed` or `unreachable`.

The shortcut above the account menu and the links on New fleet and Apps & tools copy a prompt for the person's AI app.
It specifies the exact server for that deployment.

Manual setup shows one value at a time. The person can select it if clipboard access fails.

The public [setup page](https://agentsfleet.net/agents) offers a prompt for hosted access and keeps the terminal installer separate.
The app asks for access in the browser. Only the app can tell whether setup succeeded.

The existing MCP servers list gives tools to fleets and stays separate.

### New fleet

Opening **New fleet** (`/w/{workspaceId}/fleets/new`) shows a message box.
Choose a suggestion from `public/fleet-starters.json` to fill the box, then edit the text before sending.
Opening the model picker loads the workspace's model choices.

When you sign in at `/`, the server selects your default workspace and looks up its first fleet.
The server redirects you to that conversation or to **New fleet** if the workspace has no fleets.

The destination page loads the workspace switcher, balance and invitations.
The billing page also reads the global model catalog to display model names.

`/w/{workspaceId}/fleets` redirects to the first fleet, or to **New fleet** when the workspace has none.

Sending your first message creates the fleet.
The app calls `POST /v1/workspaces/{workspace_id}/fleets` and shows a loading indicator until the conversation opens.
The browser then replaces the current URL with the fleet's URL.

If creation fails, the app restores your text and shows **Resend** with the error code.
For example, `UZ-FLEET-005` means the workspace has no usable model.
[Data flow](./data_flow.md) explains how the server creates a fleet and handles retries.

### The fleet page

The sidebar's **Your Fleets** button shows or hides the workspace's fleet list (`components/layout/SidebarFleets.tsx`, `RecentFleetList.tsx`).
**Fleet actions** holds **Archive**, permanent **Delete** and **Saved memories**.

[Workspace search](../../ui/packages/app/components/layout/WorkspaceSearch.tsx) reuses unchanged result rows as you type or more fleets arrive.
When a later page updates a fleet, the row shows the new name and opens the updated fleet.

The fleet page loads only the lists you can read.
Schedules require `schedule:read`, triggers and repositories require `fleet:read`, and effective access requires `access:read`.

The [fleet client](../../ui/packages/app/lib/api/fleet-client.ts) requests only core memories on each page.
It shows a pin only when the current fleet wrote the entry.

The lists can refresh after a turn finishes or someone approves a request.
`components/domain/fleet/FleetListSections.tsx` shows each list beside the chat.
In the routes below, `F` stands for the [fleet's API path](./api_resources.md#what-it-is).

| List | Reads | A person's action |
|---|---|---|
| **Wakes on** | `GET F/schedules` and `GET F/triggers` | remove a schedule or trigger |
| **Can access** | effective workspace apps, host-bound secrets, and MCP servers from `GET F/access` | **Restrict** sends `POST F/access-restrictions`; **Allow** sends `DELETE F/access-restrictions/{id}` |
| **Repositories** | checkout repositories from `GET F/repositories` | remove sends `DELETE F/repositories/{id}` |
| **Remembers** | pinned entries from `GET F/memories?category=core` | remove sends `DELETE F/memories/{key}` |

The fleet inherits its workspace's connected apps, host-bound secrets, and enabled MCP servers automatically.
If you restrict a resource on a fleet, `request_access` can ask to [restore it](user_flow.md#access).

The chat then shows an access-restore card with **Approve** and **Deny**.
A 403 response leaves the card open with the error message.

The [approval reader](../../ui/packages/app/components/domain/approvals/use-fleet-approval.ts) checks the workspace approvals API for pending requests.
If the lookup fails and the app knows of no pending requests, it shows **Couldn’t check approval status**.

Select **Try again** to repeat the lookup.
The [approval summary](../../ui/packages/app/components/domain/approvals/FleetApprovalSummary.tsx) stays open and clears the notice when the API confirms the list is empty.

Changing the model in the header sends one `PATCH F` with `model_ref`.
New fleets start with **Public internet** on and **Packages** off.
Changing either switch sends one `PATCH F`.

### Files and run details in chat

The composer shows the draft filename and a remove button.
A confirmed upload links to the same-origin `/live` proxy for the [turn download](./api_resources.md).

Selecting the filename starts a browser download.
The **Save as…** hint appears on hover and keyboard focus and stays visible on touchscreens.

The server resolves the session for every request and streams the verified response.
A guest path in Markdown carries no download authority.

When an answer links into `/workspace/`, the stream loads its saved turn once.
Only an exact match in that answer’s `artifacts` array enables the same filename control.
While files are pending, the thread refreshes progress with one abortable read per reply.

**Cancel** and **Retry** act inline. A ready filename saves directly.
The proxy sets no time limit of its own and streams the body until completion, disconnect or the [host's limit](./config_reference.md#app).

Markdown image destinations use the control too. The browser never fetches a guest path.
Reopening the conversation uses the bindings on the history page.

A scheduled wake-up offers **Run details** in place.
Opening it fetches the recorded result.

Expand **Technical details** for request context and any runner diagnostic.
Escape closes the panel and returns focus to the trigger.

### The chat stream in the browser

```text
FleetThread
  ├─ FleetStreams (one per account, workspace and signed-in person)
  │    ├─ ChatConnection: direct fetch SSE (or EventSource fallback), deadlines, reconnects, cleanup
  │    └─ ReplyStream: stream order, gaps, final text ── ReplyStreamDecoder
  └─ ChatThread · ChatMessageRow · ChatComposerFrame (shared with other chats)
```

`FleetStreams` groups streams by account, workspace and signed-in person (`lib/streaming/fleet-stream-registry.ts`).
Each turn's stream numbers its frames from zero.
If a number is missing, the adapter stops adding preview text and rebuilds the reply from saved turns.

The proxies forward `Last-Event-ID` unchanged.
The daemon ignores it for turn streams.

React creates stream objects during rendering without opening connections.
Effects start the streams and close them when the identity changes or the component unmounts.
`useSyncExternalStore` reads immutable snapshots so earlier rows keep their object identity.

The browser groups streaming updates into one update per animation frame.
Removing the component cancels any queued work.

When a person's text joins a live chat run, `Sent to the active run` appears below their message until the run answers it.
The label comes from `lib/streaming/fleet-stream-row.ts`.
A [durable task](./durable_tasks.md) runs separately, so a person can ask for progress while the task continues.

Logout and identity change close the streams and clear every cached reply (`lib/streaming/fleet-stream-registry.ts`).

Each activity update carries a `turn_id`.
Subagents send `subagent_spawned`, `subagent_messaged` and `subagent_settled` updates.
Background processes have two updates, `process_started` and `process_exited`.

See `lib/api/turns-types.ts` and `lib/streaming/fleet-stream-lifecycle.ts` for the frame types.
Live Server-Sent Events (`SSE`) frames fold subagent and background-process lifecycle updates directly into the fleet stream state.

`FleetLifecycleCards` (`components/domain/activity/tools/FleetLifecycleCards.tsx`) shows the role, workspace mode and whether the work has finished.
It hides internal control group paths and fencing tokens.

### Sending and reconnecting

When you press **Send**, the browser tracks the message by its operation identifier until it confirms the daemon's `202` response.
If the response gets lost, **Resend** uses the same identifier.
The daemon returns the original turn if it already accepted the message.

`lib/streaming/pending-sends.ts` keeps pending messages in `localStorage` across tabs and reloads until you send or dismiss them.
It separates messages by person, workspace and fleet.
Dismissing a message leaves a record so another tab cannot bring it back.

| Timer | Value | Source |
|---|---|---|
| Silence before the browser treats an open or connecting stream as lost | 45 s, or three missed 15 s keep-alives | `stream-recovery-window.ts` |
| Delay before showing a lost connection | 25 s for a stable connection. A connection becomes stable after 30 s of frames. | `stream-recovery-window.ts` |
| Fast reconnects | 5 attempts. The delay starts at 1 s and doubles up to 15 s, with some random variation. | `fleet-stream-reconnect.ts` |
| Retry after the fast attempts | every 30 s, shown as not live | `fleet-stream-reconnect.ts` |
| Keep an unwatched stream open | 30 s after the last viewer leaves | `fleet-stream-registry.ts` |

Returning to the tab or coming back online retries at once.

### Tasks in the chat

`FleetThread` shows unfinished tasks above the composer in `DurableTaskPanel` (`components/domain/tasks/TaskPanel.tsx`).
Select a task to read its completion statements.
The panel refreshes when the stream opens, recovers from a gap or sends `durable_task_changed`.

Select **Pause** on a task to stop its active run and keep saved progress.
For a paused or blocked task, select **Resume** to queue another attempt or **Cancel** to end the task permanently.
`components/domain/tasks/TaskControls.tsx` hides these controls for completed and cancelled tasks.

Editing a statement sends one `PATCH F/durable_tasks/{id}` with `expected_generation` and the `If-Match` header.
If the server returns 404, 409, 412 or 428, `lib/api/tasks.ts` reports that the task changed and preserves the other editor's work.
[Durable tasks](./durable_tasks.md) explains how the daemon checks for completion.

## Limits

- **Different routes use different checks.** Only chat uses the checks in `/live`. Other dashboard reads use Server Actions or the `/backend` rewrite.
- **Some components still need changes.** Most components still carry `"use client"`, and only `SecretsList` uses `useOptimistic`.
- **A compromised page can still ask Clerk for a token.** Keeping tokens out of app state cannot prevent this. Content security policy and subresource integrity offer separate protections.
- **Browser timing stays local.** The app keeps `agentsfleet.chat.submit_to_first_visible` in the browser.
- **Chat uses a patched library.** When upgrading `@assistant-ui`, keep the Bun patches and browser checks for folding, resizing and scrolling through history.

## Related pages

- [API resources](./api_resources.md) lists the routes the app calls.
- [Data flow](./data_flow.md) covers fleet creation and live updates.
- [Durable tasks](./durable_tasks.md) explains the data in the task panel.
- [Product analytics](./product_analytics.md) lists dashboard events.
- [`../AUTH.md`](../AUTH.md) explains why the dashboard uses one token.
