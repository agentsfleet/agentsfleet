# M268_002 §4 UI design and implementation plan

The design lives in the wave checkout’s [human_app.html](../../human_app.html). Open **Connected apps** for setup, **Your Fleets → Restore and verify → With MCP tools** for fleet access and chat, and **Sign-off** for the design references. The theme control applies to all preview views.

Backend Commit 2 (`24d8d6e234`) provides the workspace MCP routes on [PR #908](https://github.com/agentsfleet/agentsfleet/pull/908). PATCH uses the strong tag from the row. DELETE takes the server ID. The UI uses the saved probe result to show connection status.

## Where MCP belongs

**MCP servers** sits first on **Connected apps** at `/w/{workspaceId}/integrations`. Configuration, connection testing, and enablement all act on the same workspace record. Placing them together makes the scope understandable when a member adds a server. The section explains that all fleets in the workspace can use enabled servers even with **Allow all** off. The existing app connections follow in their own list. [Notion handoff](https://app.notion.com/p/43212108055d8131b2eae4b8871a47eb?pvs=204)

Each fleet shows enabled servers by name in **Can access**, with a link back to workspace settings. Chat shows the historical search and tool calls, including when the server has since been disabled or removed. Codex Desktop’s centralized MCP settings and explicit enabled state informed the settings list. VS Code’s server management and tool-use surfaces informed where the connection and the evidence appear. [Codex Desktop MCP settings](https://learn.chatgpt.com/docs/extend/mcp?surface=app) · [VS Code MCP settings](https://code.visualstudio.com/docs/agent-customization/mcp-servers)

## Screen design

| Surface | Design and behavior |
| --- | --- |
| Connected apps | Show each server name with its connection state. Keep configuration fields in Add and Edit. |
| Add and edit | Ask for display name, HTTPS endpoint URL, and authentication. Generate the slug from the name and append a suffix when the current workspace list already uses it. Use 1–32 lowercase letters, digits, or hyphens. **Advanced** reveals the slug for manual edits on Add. A duplicate from the server opens Advanced and focuses the field. Auth choices are **No authentication**, **Bearer token**, and **Custom header**. Bearer and custom header select an eligible existing workspace vault secret by name. Custom header also asks for the header name. An empty picker links to workspace **Secrets** and a failed secret read offers a retry. The prototype preselects **Enable for all fleets** on Add and shows the existing slug as read-only on Edit. Check the locked PATCH schema for slug mutability. |
| Test connection | Show **Connected** after a successful probe. Show a safe failure and **Retry** on failure. |
| Enable and delete | A labeled **Enabled** switch gives immediate feedback while the versioned write is pending. It restores the previous display if the write fails and shows the refreshed row on a stale version. Delete confirms the named server and its workspace-wide effect. Cancel receives initial focus. Pending delete keeps the dialog open, and a failure leaves the retry action available. |
| Fleet summary and chat | **Can access** uses read-only rows for enabled workspace MCP servers. In the existing activity group, a search row shows the query and reveals named tool pills. A call row shows the formatted tool name, server badge and recorded status. Its **Arguments** and **Result** open independently. **Running**, **Succeeded**, **Failed**, **Interrupted**, and **Unconfirmed** follow the recorded trace. Historical calls retain their names when the current directory lacks the slug. |

The HTML refresh keeps Clear Signal’s Manrope, Commit Mono, and Phosphor glyphs across the app. Navigation and header glyphs sit directly on the surface. Active pages use a small accent mark and emphasized text on an unfilled background in both themes. A quiet outer border groups the MCP rows. Dividers, aligned actions, and a row-level error keep connection states legible. For app implementation, use the shared section, panel, button, dialog, field, alert, disclosure and time components. Use 13px/20px desktop controls, 16px phone inputs, visible keyboard focus, reduced-motion support, and 44px phone targets. Format recorded times with the shared `Time` component and preserve the wire timestamp. [Clear Signal](https://github.com/agentsfleet/agentsfleet/blob/a91c90036/docs/DESIGN_SYSTEM.md)

## Authentication findings

OAuth is the standard for interactive sign-in to protected remote MCP servers. The provider redirects the browser back to the client with a code. The client exchanges it for a bearer access token and may also receive a refresh token. A saved credential can be sent directly when a provider documents that option. Codex is the client if you run `codex mcp login notion`. In the app’s browser sign-in design, the `agentsfleet` backend is the client. [Model Context Protocol authorization specification](https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization) · [Notion MCP setup](https://developers.notion.com/guides/mcp/get-started-with-mcp)

| Provider | What works with the planned form |
| --- | --- |
| GitHub | Use **Bearer token** with a GitHub personal access token (PAT). GitHub also documents OAuth for compatible hosts. [Official GitHub MCP server](https://github.com/github/github-mcp-server#remote-github-mcp-server) |
| Linear | Use **Bearer token** with a Linear API key or compatible OAuth access token. Linear also offers interactive OAuth. [Linear MCP](https://linear.app/docs/mcp) |
| Datadog | Use **Bearer token** with a personal or service access token for your Datadog site. The older API-key and application-key method uses two headers. [Datadog authentication](https://docs.datadoghq.com/mcp_server/setup/#authentication) |
| Stripe | Use **Bearer token** with an agent API key. Acting on behalf of a connected account also requires `Stripe-Account`. [Stripe MCP](https://docs.stripe.com/mcp) |
| Context7 | Use **Bearer token** with the Context7 API key. The installer also supports OAuth. [Context7 setup](https://github.com/upstash/context7#installation) |
| Atlassian | **Bearer token** is available for supported service accounts when the organization enables API-token authentication. Personal API tokens use Basic authentication. [Atlassian authentication](https://support.atlassian.com/atlassian-ai-gateway/docs/authentication-and-authorization/) |
| Composio | Use **Custom header** with `x-api-key` when the Composio organization requires a key, which is the default for new organizations. Use the generated MCP URL. Users authenticate the underlying toolkits in Composio. [Composio toolkit server](https://docs.composio.dev/docs/single-toolkit-mcp) |
| Notion | The hosted setup guides users through OAuth sign-in. Plan an OAuth connection flow for it. [Notion MCP setup](https://developers.notion.com/guides/mcp/get-started-with-mcp) |
| Sentry | The hosted MCP server explicitly uses OAuth for all connections. Use Linear as the bearer example for this wave. [Sentry MCP setup](https://mcp.sentry.dev/) |

The API currently models one credential header. Provider setups that require multiple simultaneous headers need an explicit schema decision. Keep the bearer and custom header examples scoped to the provider’s documented single-header path.

### Browser sign-in for more than one MCP provider

The HTML demonstrates one **Browser sign-in (OAuth)** option for any HTTPS endpoint. Notion and Sentry begin in **OAuth sign-in required**. An added server follows the same row action and consent preview. After approval, the row shows **Connected**. The fleet summary includes it when enabled. **App connections** is for built-in connectors such as the GitHub App, while hosted Notion and Sentry remain in **MCP servers**.

- Extend the workspace MCP API with an OAuth auth kind, connection state and a start-sign-in action linked to the saved server ID. Use the existing workspace credential and capability checks. Keep server connection status separate from the enablement switch.
- Discover the authorization server from the remote endpoint’s MCP protected-resource metadata. Use supported client registration and an authorization-code flow with Proof Key for Code Exchange (PKCE). Rotate the one-time state and bind it to the authorizing person, workspace, server, and return route.
- Exchange the authorization code on the backend and store the access token and any refresh credential in the workspace vault. Resolve the token for calls to the authorized resource, refresh the credential when supported, and show **Sign in again** after revocation or expiry. Never serialize tokens into the dashboard, activity or analytics.
- Exercise the same flow against two provider fixtures and a newly added server. Cover canceled consent, token expiry, workspace switching and explicit fleet enablement. Provider setup that needs a registered client ID should show its required configuration. The real flow requires a backend OAuth addition to the locked API surface before the React UI can rely on it.

## UI-1 · Typed MCP API and Server Actions

**Commit message** `feat(app): add typed workspace MCP actions`

- Add `ui/packages/app/lib/api/mcp-servers.ts` beside `connectors.ts`. Use the shared `request` / `requestWithEtag` transport with URL-encoded workspace and server segments. A pure shared module may expose DTOs and validation to the form. Keep the HTTP module on the server. Match the locked OpenAPI field types, nullability and allowed mutations.
- Add `app/(dashboard)/w/[workspaceId]/integrations/mcp-actions.ts`. Wrap create, patch, delete, and probe in `withToken`. Validate input server-side and share the slug and HTTPS shape checks with the form. Validate the auth-kind combination and pass a vault reference using the defined fields. The backend decides whether a hostname is reachable and whether the referenced secret exists and is eligible.
- Send the known quoted tag verbatim in `If-Match`. On PATCH success, return the canonical view and newer tag from the location declared by OpenAPI. Represent 204 as a successful void result. Work through the DELETE precondition at the handoff. §2 groups PATCH and DELETE under optimistic concurrency, while the listed interface and Notion name a required tag only for PATCH.
- Model failures with the existing serializable `ActionResult` pattern, preserving status and `errorCode`. Apply `presentErrorString` and a safe MCP message mapping. Only pass a probe reason when the API defines it as safe to display. Test the exact HTTP methods and statuses, header forwarding, workspace scoping, body fields for each auth kind, omitted versus explicit null PATCH fields, malformed input, auth refusal, and 204 decoding. Verify the browser-facing payload contains no credential values or transport headers.

| Locked surface to verify | Expected from the handoff |
| --- | --- |
| `GET /v1/workspaces/{workspace_id}/mcp-servers` | 200 and `{ items: McpServerView[] }` |
| `POST /v1/workspaces/{workspace_id}/mcp-servers` | 201 and canonical `McpServerView` |
| `PATCH /v1/workspaces/{workspace_id}/mcp-servers/{server_id}` | 200 and canonical `McpServerView`, required `If-Match` |
| `DELETE /v1/workspaces/{workspace_id}/mcp-servers/{server_id}` | 204, confirm required headers from OpenAPI |
| `POST /v1/workspaces/{workspace_id}/mcp-servers/{server_id}/probe` | 200 with `ok`, `tool_count`, `tools[{name, description}]`, `latency_ms` and `error` |

Use the authenticated Server Component reads and Server Action boundary used by Connected apps. Keep backend tokens on the server, mutations in the Server Actions, and client-only state in interactive leaves. [Web app architecture](https://github.com/agentsfleet/agentsfleet/blob/a91c90036/docs/architecture/web_app.md) · [Shared request transport](https://github.com/agentsfleet/agentsfleet/blob/a91c90036/ui/packages/app/lib/api/client.ts) · [withToken](https://github.com/agentsfleet/agentsfleet/blob/a91c90036/ui/packages/app/lib/actions/with-token.ts)

## UI-2 · Workspace MCP server management

**Commit message** `feat(app): manage workspace MCP servers in Connected apps`

- Compose the section in `integrations/page.tsx` alongside `ConnectorStatus`. Read the MCP list through the server credential path. Fetch vault secret metadata through the existing `listSecrets` read, project eligible names only, and preserve ready, empty, and failed picker states. Load the MCP and provider data independently so one failure leaves the other section available.
- Add `integrations/components/McpServersSection.tsx` and small row, form, components where they keep responsibilities clear. Reuse the workspace notice and design-system primitives. Key each row by server ID. Use the discriminator in the auth field to show the relevant inputs and submit only their fields. Apply resource and workspace permissions from the locked API and handle refused mutations in place.
- Use `useOptimistic` inside the row’s mutation transition. Keep the confirmed record apart from the tentative enabled flag. Serialize writes on that row and keep the affected controls visible. Adopt the canonical record and its tag on success. After 412 or 428, fetch the latest record using the list endpoint, reconcile by ID, and present a fresh state before accepting another write. A stale form keeps unsaved values visible and offers **Load current settings** with an explicit new save. An uncertain read-back stays recoverable. Never silently replay a stale write.
- Read back probe metadata and the current tag after either outcome if the API changes the record. Updating a row’s probe status must not replace a newer mutation or a different server’s state. Scope the snapshot and pending actions to the selected workspace. Discard previous connection status when endpoint or credentials change.
- Add typed product events for opening the Add dialog using `captureProductEvent` and the existing allowlist. The daemon owns `mcp_server_added`. Capture confirmed UI milestones only and keep endpoint text, tool arguments and results, query strings, headers, secret names and values out of events and autocapture on this surface.
- Unit-test the empty and unavailable states, the auth selector, the empty vault link, optimistic rollback, version replacement, probe pending → success/failure, a status-only probe result, delete cancellation and refusal, and allowed analytics properties. Review the common add-and-test journey on desktop and phone against the handoff’s 30-second goal with an eligible secret already in the vault.

### Error copy and recovery

| Response | What the member sees and can do |
| --- | --- |
| `UZ-MCP-001` / 404 | **This server is no longer available.** Reload the list, clear a removed row after confirmation, and return focus to a remaining action. |
| `UZ-MCP-002` / 409 | **This slug is already in use. Choose a different one.** Keep the draft and focus Slug. |
| `UZ-MCP-003` / 400 | **Enter a public HTTPS endpoint.** Keep the URL editable. Local shape validation handles malformed or non-HTTPS input. The recorded error covers URLs the backend refuses. |
| `UZ-MCP-004` / 400 | **Choose an existing workspace secret.** Refresh eligible names and retain the rest of the draft. Link to **Secrets** when there are no choices. |
| `UZ-MCP-005` / 502 | Show the safe upstream reason, for example **The endpoint timed out. Check its availability and retry.** Keep **Retry** in the affected row and update the last test state. |
| 412 / 428 | **This server changed elsewhere. Current settings are shown. Review them and try again.** Recover with the current record and tag. A form conflict shows **Load current settings**. |

[Connected apps source](https://github.com/agentsfleet/agentsfleet/tree/a91c90036/ui/packages/app/app/%28dashboard%29/w/%5BworkspaceId%5D/integrations) · [Product analytics](https://github.com/agentsfleet/agentsfleet/blob/a91c90036/docs/architecture/product_analytics.md)

## UI-3 · Fleet access, lazy tool activity, and Playwright

**Commit message** `feat(app): show workspace MCP access and recorded tool activity`

- Start the workspace MCP read alongside the server reads in the fleet detail route. Send names and slugs for enabled servers to `components/domain/fleet/FleetListSections.tsx`. Render their rows under **Can access**, before or after the existing grants according to their shared component order, with one workspace link. Keep grant removal on the grant rows. Enabled MCP rows carry no controls for grant management, and the fleet’s **Allow all** value does not control their visibility.
- Rendering a fleet after navigation or refresh reads current workspace access again. Keep a failed MCP read local to its list. Reuse the existing fleet reload behavior if there is a matching workspace-list invalidation event. Keep MCP loading separate from the first transcript paint.
- Keep `FleetRegisteredTool` and `ToolCallRow` as the assistant-ui render path. Add `tool_search` to typed presentation and use the existing generic backend fallback for valid `mcp__<slug>__<tool>` names. Parse the first namespace delimiter after the slug and preserve the remaining tool name. Resolve display names using workspace metadata if available, with a slug fallback for history. Keep call IDs stable across running and settled data.
- Build pill data from the recorded output. The checked-in Guffbolt search emits lines of `name: description`, a success footer, or a no-match sentence. Confirm how Backend Commit 3 records those fields before choosing the parser and fixtures. Use the recorded query and safe, validated tool names. On malformed, missing or truncated evidence, retain the recorded status and a safe available preview. Render pills as text.
- Render MCP arguments and results only when opened through the existing detail and output pipeline. Use separate disclosures, retain empty versus missing results, and keep the long-output behavior. Depend on the runner’s scrubbing and exclude credential and transport-header fields from any UI projection. Never assemble transport metadata for a tool call in the browser.
- Add `mcp-servers-integrations.spec.ts` and `mcp-chat-activity.spec.ts` under `ui/packages/app/tests/e2e/`. The prototype specs in `human-app-mcp.spec.ts` exercise the static reference and shared theme. The two application specs mount the shipped React surfaces with scoped fixtures. [Fleet list](https://github.com/agentsfleet/agentsfleet/blob/a91c90036/ui/packages/app/components/domain/fleet/FleetListSections.tsx) · [Tool renderers](https://github.com/agentsfleet/agentsfleet/tree/a91c90036/ui/packages/app/components/domain/activity/tools) · [Guffbolt search output](https://github.com/agentsfleet/agentsfleet/blob/a91c90036/rustd/guffbolt/src/tools/search.rs)

## Playwright specifications for make dry-app

Wire the Integrations cases through the resource browser fixture using the real interactive section and test-only Server Action adapters, following `resource-settings-actions.ts`. Use the fleet chat fixture and `FleetToolRegistry` for transcript tests. Seed independent state per test and hold individual mock responses with deferred promises to observe pending and rollback behavior. Browser request interception applies to the fixture transport. Verify real server-to-backend method, body, and header behavior in the UI-1 unit tests. The default Playwright configuration runs Chromium and mobile Chromium. Cover both themes, keyboard focus and 320px wrapping. [Dry target](https://github.com/agentsfleet/agentsfleet/blob/a91c90036/make/dry.mk) · [Playwright projects](https://github.com/agentsfleet/agentsfleet/blob/a91c90036/ui/packages/app/playwright.config.ts)

| Playwright test | Arrange, act and assert |
| --- | --- |
| `mcp_servers_integrations_flow` · §4.1 | Start with an empty MCP list, existing OAuth records, and a custom vault secret. Open Add with Enter. Enter a display name and a public HTTPS endpoint. Confirm Advanced starts collapsed and the create request contains the generated slug. Choose Custom header, select the vault name and save. Assert one create, the returned row, and focus on **Test connection**. Verify the Connected status. Edit the display name using the current tag and confirm the existing slug is retained. Disable and re-enable using the tags returned by the preceding writes. Cancel Delete, then confirm it. Verify a single delete, empty state, retained OAuth records, and returned focus. Include no-auth and bearer UI variants. |
| `mcp_probe_status_only` | Probe a disabled server. Verify Connected and that fleet enablement stays off. The connection UI exposes no tool inventory or timings. |
| `mcp_rejects_duplicate_slug` | Resolve create with 409 / `UZ-MCP-002`. Assert the Slug error and focused field, retained draft, and unchanged row count. Correct the slug and save once. |
| `mcp_explains_invalid_endpoint` | Enter a non-HTTPS URL and assert field feedback without a create request. Then enter an HTTPS URL whose mock response is 400 / `UZ-MCP-003`. Assert the code, retained URL, and unchanged row count. Only fixture endpoints are used. |
| `mcp_recovers_missing_vault_secret` | Offer a vault reference, remove it from the fixture before submit, and return 400 / `UZ-MCP-004`. Assert the rest of the draft stays, the refreshed picker offers the real workspace Secrets route when empty, and the submitted body contains only the reference and selected auth fields. Cover a failed vault read separately from a confirmed empty list. |
| `mcp_probe_failure_can_retry` | Return 502 / `UZ-MCP-005` with a curated timeout reason. Verify the row shows the reason and Retry, and reads back probe metadata. Retry and return success. Verify the error clears and the row shows Connected. Test one additional refusal with raw debug details and assert only the safe message is shown. |
| `mcp_stale_etag_rolls_back` | Start at quoted tag `"3"`. Hold PATCH and assert the immediate optimistic state. Return 412, then return the authoritative row at `"4"` with a different display name and the original enabled value. Assert rollback, new display name, retained focus, a visible explanation, and no automatic PATCH replay. Retry explicitly and assert the next request uses `"4"` exactly. Repeat the recovery UI with 428 and cover stale Edit preserving its draft. |
| `mcp_fleet_access_is_workspace_scoped` | Seed two fleets in workspace A, with one enabled and one disabled server, and a differently named server in workspace B. Both A fleets see the same enabled names with **Allow all** off and no MCP approval, per-server switch or revoke action. Workspace B shows its own row. Confirm that a subsequent visit after a workspace toggle or deletion shows the new access, and that old tool history remains readable. |
| `mcp_chat_activity_rendering` · §4.2 | Seed a recorded search and call for `mcp__linear__list_issues`, using the Backend Commit 3 trace shape. Check the query, discovered pills, server badge, formatted name, running → settled outcome, and collapsed-by-default **Arguments** and **Result**. Open them separately with the keyboard. Assert credential and raw header sentinel values remain absent in DOM and copied output. Include a confirmed no-match search, malformed or truncated result, and a historical call with an unknown server slug. |
| `mcp_mutation_read_errors_are_recoverable` | Return `UZ-MCP-001` after another editor deletes a row. Confirm the list refresh and stable focus. Refuse Delete with a retryable response and assert the modal and existing row stay open. Fail the initial list read and verify Retry and a usable OAuth list. Confirm empty state appears only for a successful empty read. |

Run `make dry-app` at UI-3 and before marking §4 complete. Its Vitest and Playwright output provides the UI evidence. The backend integration tests for actual tool discovery, invocation, workspace egress, and secret scrubbing remain separate evidence on the same PR.
