# `agentsfleet` UI Visual, Usability, Bundle Size & Fleet Chat Performance Review

**Date:** Dec 26, 2026  
**Branch:** `feat/org-apps-and-repo-picker`  
**Prepared for:** Indy & ChatGPT 6.3 Astra  
**Reference baseline:** [`docs/human_app.html`](../../human_app.html) (commit `5202d86153375138e7cc29c6a1317fc9e2e9edd81`, SHA-256 `2cc13bd90373266dce3eb55827495e16d2b88a1461b2bb459a9ca588b465be32`)

---

## 1. Visual Parity & Alignment Audit (Dark/Light × `1440px` / `375px` / `200%` Zoom)

Automated Playwright checks ([`ui/packages/app/tests/e2e/repo-picker-parity.spec.ts`](../../../ui/packages/app/tests/e2e/repo-picker-parity.spec.ts)) compared global Search (`WorkspaceSearch`) against `RepositoryDirectoryDialog` and `ConfigureBranchesDialog`. Tests ran in dark and light themes across `1440×900`, `375×812`, and `200%` browser zoom (`720×450` at 2× scale).

### Measured Geometry Matrix ([`comparison-metrics.json`](./org-apps-ui-bundle-perf-review-2026-12-26/comparison-metrics.json))

| Surface | Theme | Viewport | Dialog Width | Heading→Search Gap | Min Row Height | Page / Dialog Overflow |
| --- | --- | --- | ---: | ---: | ---: | --- |
| Global Search (`Go to`) | Dark / Light | `1440px` | `540px` | `20px` | `44px` | `false` / `false` |
| Repo Picker (`Choose repositories`) | Dark / Light | `1440px` | `540px` | `20px` | `44px` | `false` / `false` |
| Global Search (`Go to`) | Dark / Light | `375px` | `343px` | `20px` | `44px` | `false` / `false` |
| Repo Picker (`Choose repositories`) | Dark / Light | `375px` | `343px` | `20px` | `44px` | `false` / `false` |
| Global Search (`Go to`) | Dark / Light | `200% zoom` | `540px` | `20px` | `44px` | `false` / `false` |
| Repo Picker (`Choose repositories`) | Dark / Light | `200% zoom` | `540px` | `20px` | `44px` | `false` / `false` |
| `Configure branches` (68-char branch) | Dark / Light | `1440` / `375` / `200%` | `540` / `343` / `540` | N/A | `>= 44px` touch | `false` / `false` |

### Captured Side-by-Side Screenshots

- **Dark `1440px`:** [Search](./org-apps-ui-bundle-perf-review-2026-12-26/compare-search-dark-1440.png) · [Repo picker](./org-apps-ui-bundle-perf-review-2026-12-26/compare-repo-picker-dark-1440.png) · [Reference repo picker](./org-apps-ui-bundle-perf-review-2026-12-26/reference-repo-picker-dark-1440.png) · [Configure branches](./org-apps-ui-bundle-perf-review-2026-12-26/compare-branches-dark-1440.png)
- **Light `1440px`:** [Search](./org-apps-ui-bundle-perf-review-2026-12-26/compare-search-light-1440.png) · [Repo picker](./org-apps-ui-bundle-perf-review-2026-12-26/compare-repo-picker-light-1440.png) · [Configure branches](./org-apps-ui-bundle-perf-review-2026-12-26/compare-branches-light-1440.png)
- **Mobile `375px`:** [Search dark](./org-apps-ui-bundle-perf-review-2026-12-26/compare-search-dark-375.png) · [Search light](./org-apps-ui-bundle-perf-review-2026-12-26/compare-search-light-375.png) · [Repo picker dark](./org-apps-ui-bundle-perf-review-2026-12-26/compare-repo-picker-dark-375.png) · [Repo picker light](./org-apps-ui-bundle-perf-review-2026-12-26/compare-repo-picker-light-375.png) · [Configure branches dark](./org-apps-ui-bundle-perf-review-2026-12-26/compare-branches-dark-375.png) · [Configure branches light](./org-apps-ui-bundle-perf-review-2026-12-26/compare-branches-light-375.png)
- **`200%` browser zoom:** [Search dark](./org-apps-ui-bundle-perf-review-2026-12-26/compare-search-dark-zoom200.png) · [Search light](./org-apps-ui-bundle-perf-review-2026-12-26/compare-search-light-zoom200.png) · [Repo picker dark](./org-apps-ui-bundle-perf-review-2026-12-26/compare-repo-picker-dark-zoom200.png) · [Repo picker light](./org-apps-ui-bundle-perf-review-2026-12-26/compare-repo-picker-light-zoom200.png) · [Configure branches dark](./org-apps-ui-bundle-perf-review-2026-12-26/compare-branches-dark-zoom200.png) · [Configure branches light](./org-apps-ui-bundle-perf-review-2026-12-26/compare-branches-light-zoom200.png)

### Visual & Structural Defects Caught and Fixed on This Branch

1. **Long branch trigger overflow (`ConfigureBranchesDialog`):** Radix `<SelectValue>` wrapped text inside an unconstrained `<span>`, pushing a 68-character branch name past the dialog edge. Fixed in [`ConfigureBranchesDialog.tsx`](../../../ui/packages/app/components/domain/fleet/ConfigureBranchesDialog.tsx) with `overflow-hidden`, inner truncation, and `collisionPadding={12}` for `200%` zoom.
2. **Search and repo-picker focus outline parity:** [`switcher-styles.ts`](../../../ui/packages/app/components/shared/switcher-styles.ts) initially applied `ring-2 ring-offset-2`, diverging from the reference outline. Restored the exact `2px solid` outline with `0px` offset (`outline-foreground`).
3. **`WorkSection` heading wrapper regression:** Wrapping every `WorkSection` `<h2>` in a flex `<div>` shrank full-width headings from `262px` to `56px`. Fixed in [`WorkSection.tsx`](../../../ui/packages/app/components/domain/shared/summary/WorkSection.tsx) to render `<h2>` directly when no header `action` exists.
4. **Design-system checkbox alignment and decomposition:** Migrated [`RepositoryDirectoryDialog.tsx`](../../../ui/packages/app/components/domain/fleet/RepositoryDirectoryDialog.tsx) to `@agentsfleet/design-system`'s `<Checkbox>`. Split `RepositoryDialogs.tsx` into `RepositoryDirectoryDialog.tsx` and `ConfigureBranchesDialog.tsx`, and split `McpServerEditor.tsx` with `McpServerFormFields.tsx`.
5. **Organization Model Context Protocol (MCP) checkbox copy:** Aligned [`McpServerEditor.tsx`](../../../ui/packages/app/app/(dashboard)/settings/apps/components/McpServerEditor.tsx) to `"Enable for fleets in all workspaces"` matching `docs/human_app.html:4380`.

### Remaining Visual Discrepancies & Usability Polish Opportunities (for Astra)

1. **Row-level keyboard focus parity between Search and Repo Picker:**
   - `WorkspaceSearch` outlines the full `44px` `<a>` row. `RepositoryDirectoryDialog` focuses the `<Checkbox>` inside the row `<div>` with a muted row fill.
   - Applying `focus-within:outline-2 focus-within:outline-foreground` on the row container makes keyboard focus identical across both dialogs.
2. **Sub-pixel cross-OS font-width fragility at `320px` and in count badges:**
   - On macOS CoreText, `Commit Mono` wraps `"mcp.hubspot.com"` onto two lines inside [`HostedMcpConnection.tsx`](../../../ui/packages/app/app/(dashboard)/settings/apps/components/HostedMcpConnection.tsx) at `320px` next to the `56px` rail. Tightening mobile row padding or adding `truncate` with `title={hostname}` prevents single-character wraps.
   - In [`models-team-parity.spec.ts`](../../../ui/packages/app/tests/e2e/models-team-parity.spec.ts), single-digit `.section-count` badges render at `25.45px` on macOS CoreText versus `25px` on Linux. Setting `min-w-[26px]` removes platform font-metric flakiness.
3. **Focus-ring inconsistency across design-system controls:**
   - [`Select.tsx`](../../../ui/packages/design-system/src/design-system/Select.tsx) uses `ring-2 ring-offset-4`, `Button` uses `ring-2 ring-offset-2`, and switcher rows use `outline-2 outline-offset-0`. Standardizing on one CSS custom-property focus ring token unifies visual hierarchy and reduces utility duplication.
4. **Pre-existing `aft-ui-audit --local` fixture drift (unrelated to org-apps/repo-picker):**
   - Running `aft-ui-audit --local` passed `walkthrough-search-web`, `markdown-and-progress`, `chrome-shortcuts-usage`, `files-delivered`, `sidebar`, and `navigation`.
   - It flagged one pre-existing fixture mismatch in `three-tier-error-model` waiting for `li[data-state="recovered"]` text `/Exit 1 (recovered)/`. Aligning the offline React probe with `docs/human_app.html` resolves this drift.

---

## 2. Production Bundle Size Analysis (Measured)

Build command: `cd ui/packages/app && bun run build && bun run size` (Next.js 16.5.3 Turbopack, zero build errors, **all 17 `.size-limit.mjs` checks PASS**).

### Route Budget vs. Measured Gzipped Size

| Bundle / Route | Measured Gzipped | `.size-limit.mjs` Cap | Remaining Headroom | Risk |
| --- | ---: | ---: | ---: | --- |
| Framework runtime | `136.03 kB` | — | — | Baseline |
| Authenticated dashboard shared | `292.65 kB` | `294.91 kB` | **`2.26 kB`** | **Very tight** |
| `/w/[workspaceId]/secrets` incremental | `66.63 kB` | `67.58 kB` | **`0.95 kB`** | **Critical headroom** |
| `/w/[workspaceId]/fleets/[id]` incremental | `91.93 kB` | `100.35 kB` | `8.42 kB` | Total first-load **~`384.6 kB` gz** |
| `/w/[workspaceId]/fleets/new` incremental | `0.46 kB` | `1.02 kB` | `0.56 kB` | Most code sits in dashboard shared |
| `/settings/apps` incremental | `11.27 kB` | `12.80 kB` | `1.53 kB` | Clean (`McpServerEditor` lazy-loaded) |
| `/w/[workspaceId]/settings/models` incremental | `73.21 kB` | `78.85 kB` | `5.64 kB` | Tight |
| `/w/[workspaceId]/turns` incremental | `69.79 kB` | `75.78 kB` | `5.99 kB` | Moderate |
| Total `.next/static/chunks/*.js` (98 chunks) | `1,273.8 KiB` gz (`3,970.9 KiB` raw) | — | — | High aggregate client payload |

### Top 15 Production JavaScript Chunks (Measured from `.next/static/chunks/`)

| Rank | Gzipped | Raw | Primary Contents |
| ---: | ---: | ---: | --- |
| 1 | **`117.1 KiB`** | `352.7 KiB` | `posthog-js` (full analytics + session recording client) |
| 2 | **`104.0 KiB`** | `335.9 KiB` | `@assistant-ui/react` + Next.js runtime bridges |
| 3 | **`90.3 KiB`** | `292.3 KiB` | `@assistant-ui/react-markdown`, `micromark`, `remark`, `mdast`, `FleetMarkdown` |
| 4 | **`65.3 KiB`** | `207.1 KiB` | `@assistant-ui` + Markdown / thread rendering helpers |
| 5 | `64.8 KiB` | `205.1 KiB` | `react-dom` |
| 6 | **`48.8 KiB`** | `151.1 KiB` | `@assistant-ui` + Radix UI primitives |
| 7 | `39.8 KiB` | `145.0 KiB` | `react-dom` + `@clerk/nextjs` + Next.js runtime |
| 8 | `38.5 KiB` | `110.0 KiB` | Shared runtime polyfills / telemetry helpers |
| 9 | **`31.4 KiB`** | `111.0 KiB` | **`zod`** (client chunk #1) |
| 10 | `31.0 KiB` | `114.3 KiB` | Next.js App Router client navigation runtime |
| 11 | `26.9 KiB` | `86.8 KiB` | `@clerk/nextjs` auth primitives |
| 12 | **`17.4 KiB`** | `52.5 KiB` | **`zod`** (client chunk #2) |
| 13 | `17.2 KiB` | `55.9 KiB` | Radix UI dialog/menu/select primitives |
| 14 | `16.2 KiB` | `49.8 KiB` | `@tanstack/react-table` (used on tabular views like Secrets/Turns) |
| 15 | **`16.1 KiB`** | `56.2 KiB` | `FleetListSections` + eagerly bundled repository dialogs |

---

## 3. Non-Standard Approaches, Code Bloat & Duplication Hotspots

1. **Dual runtime schema libraries shipped to the browser (`zod` and `valibot`):**
   - `zod` ships **48.8 KiB gzipped** across two browser chunks. Six `"use client"` modules and shared `lib/api/*` schema modules import it directly.
   - Meanwhile, seven Fleet Chat streaming and activity modules (`fleet-activity-trace.ts`, `fleetReplyMessage.ts`, `subagent-receipt.ts`, `fleet-stream-attempt.ts`, `fleet-stream-tool-trace.ts`, `fleet-tool-call-reader.ts`, `task-activity.ts`) use `valibot`.
   - **Impact:** Consolidating browser schemas onto `valibot` removes **~`35–48 KiB` gzipped** from dashboard shared and Secrets. That restores headroom on `authenticated dashboard shared` (`2.26 kB` left) and `/w/[workspaceId]/secrets` (`0.95 kB` left).
2. **Eagerly imported `RepositoryDirectoryDialog` and `ConfigureBranchesDialog` in both Fleet routes:**
   - Both dialogs are statically imported by [`NewFleetChat.tsx`](../../../ui/packages/app/components/domain/fleet/NewFleetChat.tsx) and [`FleetListSections.tsx`](../../../ui/packages/app/components/domain/fleet/FleetListSections.tsx), even though they remain closed until clicked.
   - Compare with [`McpServersSection.tsx`](../../../ui/packages/app/app/(dashboard)/settings/apps/components/McpServersSection.tsx) (`const ServerEditor = lazy(...)`), which keeps `/settings/apps` at `11.27 kB` gz. Lazy-loading both dialogs trims initial parse cost immediately.
3. **Full `posthog-js` eagerly bundled into dashboard shared (`117.1 KiB` gz):**
   - `posthog-js` is the single heaviest JS dependency, larger than `react-dom` (`64.8 KiB` gz) and `@assistant-ui` core (`104.0 KiB` gz).
   - Switching to `posthog-js/dist/module.no-external` or deferring `import("posthog-js")` until `requestIdleCallback` after initial load cuts **~`60–117 KiB` gz** off first-load critical JS.
4. **Heavyweight `@tanstack/react-table` (`16.2 KiB` gz) on `/secrets` (`0.95 kB` headroom):**
   - The Secrets page renders a simple credential list with name, destination host, and row actions. Pulling `@tanstack/react-table` plus `zod` leaves `/w/[workspaceId]/secrets` under `1 kB` from its `67.58 kB` cap.
5. **Largest client modules ripe for decomposition (`>= 300 LOC`):**
   - `FleetListSections.tsx` (`435 LOC`) mixes Summary rendering, access-toggle optimistic locking, removal confirmation dialogs, and repository dialogs.
   - `NewFleetChat.tsx` (`366 LOC`), `useFleetMessageDelivery.ts` (`343 LOC`), `SteerComposer.tsx` (`304 LOC`), and `FleetListsProvider.tsx` (`303 LOC`) duplicate attachment validation and optimistic error handling.

---

## 4. Fleet Chat Conversation Performance Audit

Fleet Chat (`/w/[workspaceId]/fleets/[id]`) ships **`~384.6 kB` gzipped** first-load JS (`292.65 kB` shared + `91.93 kB` route). Long conversations (50–250+ turns) and live streaming expose five runtime bottlenecks:

1. **No message-list virtualization in the conversation thread:**
   - `react-window` is only used inside [`FleetVirtualOutput.tsx`](../../../ui/packages/app/components/domain/activity/messages/FleetVirtualOutput.tsx) for long terminal tool logs.
   - The main chat renders every historical turn eagerly via `<ThreadPrimitive.Messages>`. At 250 turns with Markdown tables, code blocks, and tool drawers, DOM nodes scale linearly and slow mobile scrolling.
2. **Full subtree remount risk on late auth load ([`FleetThread.tsx`](../../../ui/packages/app/components/domain/conversation/thread/FleetThread.tsx#L88-L92)):**
   - `<OwnedFleetThread key={JSON.stringify([props.workspaceId, props.fleetId, subject])} ... />` keys the thread, Server-Sent Events (SSE) stream, and nine Context providers on `subject`.
   - When Clerk resolves `identity.userId` after initial render, React remounts the entire conversation, tearing down and reopening the SSE stream.
3. **Nine nested Context providers and streaming re-render fan-out ([`FleetThread.tsx`](../../../ui/packages/app/components/domain/conversation/thread/FleetThread.tsx#L103-L118)):**
   - `OwnedFleetThread` subscribes directly to `useFleetTurnStream`. Every SSE frame re-renders `OwnedFleetThread`, recreates inline props (`delivery`, `turnStop`, `retries.outcomes`), and cascades through nine providers.
   - `useThreadStream` also recomputes `workTurns.flatMap(...)` (`files`) on every update, invalidating `FleetDurableTaskProvider` consumers even when uploads did not change.
4. **Heavy Markdown and AST pipeline (~`155 KiB` gz across 2 chunks) re-parsing during streaming:**
   - [`FleetMarkdown.tsx`](../../../ui/packages/app/components/domain/shared/chat/FleetMarkdown.tsx) pulls `@assistant-ui/react-markdown`, `react-markdown`, `remark-gfm`, and `remark-breaks` (~`90.3 KiB` + `65.3 KiB` gz).
   - During live streaming, each appended chunk re-parses the active assistant message from byte 0 unless completed top-level Markdown blocks are memoized.
5. **React Compiler restricted to `annotation` mode ([`next.config.ts`](../../../ui/packages/app/next.config.ts#L26-L30)):**
   - `reactCompiler: { compilationMode: "annotation" }` leaves most Fleet Chat and Summary components uncompiled. Missed manual `useMemo` or `React.memo` boundaries amplify streaming re-renders.

---

## 5. Prioritized Optimization Plan for ChatGPT 6.3 Astra

| Priority | Action | Target Area | Est. Bundle / Perf Impact |
| --- | --- | --- | --- |
| **P0** | Defer `posthog-js` import past first paint & switch to `posthog-js/dist/module.no-external` (no rrweb/toolbar) | `dashboardShared` | **`−60 to −117 KiB` gz** first-load JS |
| **P0** | Migrate client-reachable `zod` schemas (6 client files + shared `lib/api` read decoders) to `valibot` | `dashboardShared`, `/secrets`, `/fleets/[id]` | **`−35 to −48 KiB` gz**; unlocks `/secrets` headroom |
| **P0** | Lazy-load `RepositoryDirectoryDialog` & `ConfigureBranchesDialog` via `React.lazy` on open | `FleetListSections`, `NewFleetChat` | **`−8 to −12 KiB` gz** initial Fleet Chat load |
| **P1** | Isolate SSE streaming state into a dedicated store/selector (`useSyncExternalStore` per turn ID) instead of re-rendering `OwnedFleetThread` on every frame; stabilize `key` so late auth resolution never remounts SSE | `FleetThread.tsx`, `lib/streaming/` | **~5–10× fewer React renders** during active token streaming |
| **P1** | Add block-level Markdown memoization (memoize completed top-level Markdown blocks, re-parse only the trailing streaming block) + evaluate replacing `@assistant-ui/react-markdown` duplicate pipeline | `FleetMarkdown.tsx` | **Smooth 60 fps streaming** + **`−30 to −60 KiB` gz** |
| **P1** | Virtualize historical conversation turns (or apply CSS `content-visibility: auto; contain-intrinsic-size` on settled turns beyond the last 20) | `FleetThreadViewport.tsx` | **Constant layout/paint cost** at 250+ turns |
| **P2** | Enable `reactCompiler: { compilationMode: "infer" }` incrementally on `components/domain/conversation/**` & `components/domain/fleet/**` | `next.config.ts` | Eliminates accidental callback/prop churn in chat & Summary |
| **P2** | Unify focus-ring tokens, fix `320px` `mcp.hubspot.com` wrap (`truncate` + `title`), and align `RepositoryDirectoryDialog` row focus outline with `WorkspaceSearch` | `Select.tsx`, `HostedMcpConnection.tsx`, `RepositoryDirectoryDialog.tsx` | Full cross-OS visual & keyboard-focus consistency |
