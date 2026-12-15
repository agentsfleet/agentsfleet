import {launchChangeRepositories} from "./launch-review-changes";
import {LAUNCH_REVIEW_ID} from "./launch-review-activity";
import {launchReviewConversation} from "./launch-review-conversation";
import {visualWakeup} from "./refresh-wakeup-data";
import {FleetScopeProvider} from "@/components/domain/conversation/stream/FleetScope";
import { useCallback, useMemo, useState, type ReactNode } from "react";
import { AssistantRuntimeProvider, useExternalStoreRuntime, type AppendMessage, type ThreadMessageLike } from "@assistant-ui/react";
import { AppRouterContext } from "next/dist/shared/lib/app-router-context.shared-runtime";
import { Button, TooltipProvider } from "@agentsfleet/design-system";
import { ShellFrame } from "@/components/layout/ShellFrame";
import { PathnameContext, SearchParamsContext } from "next/dist/shared/lib/hooks-client-context.shared-runtime";
import { OWN_ACCOUNT } from "@/tests/helpers/workspace-fixtures";
import { FleetHeader } from "@/app/(dashboard)/w/[workspaceId]/fleets/[id]/components/FleetHeader";
import { FleetConversationLayout } from "@/components/domain/shared/summary/FleetWorkSidebar";
import { FleetThreadViewport } from "@/components/domain/conversation/thread/FleetThreadViewport";
import { SenderLabelProvider } from "@/components/domain/activity/messages/FleetMessageRow";
import { SenderNamesProvider } from "@/components/domain/shared/identity/SenderNames";
import { senderNamesFrom } from "@/lib/turns/sender-names";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { toReplyMessage, replyParts } from "@/components/domain/activity/replies/fleetReplyMessage";
import { VISUAL_SCENARIOS, visualTurns, type VisualScenario } from "./refresh-visual-data";
import { DurableTaskPanel } from "@/components/domain/tasks/TaskPanel";
import { FleetDurableTaskProvider } from "@/components/domain/tasks/FleetTaskProvider";
import { CONNECTION_STATUS, convertTurn } from "@/components/domain/conversation/stream/useFleetTurnStream";
import { RENDER_KIND, RENDER_KIND_KEY, useFleetThreadEntries } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { ACTOR } from "@/lib/turns/turn-summary";
import { FleetDetailSchema } from "@/lib/api/fleet-detail";
import { FLEET_DETAIL, MODEL, WORKSPACE, FLEET_ID } from "@/tests/helpers/fleet-fixtures";
import { useFleetUploadPreviews } from "@/components/domain/conversation/composer/useFleetUploadPreviews";
import { FLEET_CHAT_CONFIG } from "@/components/domain/activity/tools/FleetToolRegistry";
import { FleetWorkspace } from "@/components/domain/fleet/FleetWorkspace";
import { FleetListSections } from "@/components/domain/fleet/FleetListSections";
import { FleetNetworkSection } from "@/components/domain/network/FleetNetworkSection";
import { fleetMessageText } from "@/lib/chat-message-text";
import { latestFigures } from "@/lib/turns/run-summary";
import {VisualLifecycleNotice} from "./visual-lifecycle-notice";

const router = { bfcacheId: "visual-review", back() {}, forward() {}, refresh() {}, push() {}, replace() {}, async prefetch() {} };


/** Current production conversation, activity, composer, and Summary; sample data. */
export function RefreshVisualFixture() {
  const params = new URLSearchParams(location.search);
  const archived = params.has("archived");
  const repositoryLabel = params.get("repositoryLabel");
  const [started] = useState(Date.now);
  const [phase, setPhase] = useState<VisualScenario>(() => VISUAL_SCENARIOS.find(value => value === new URLSearchParams(location.search).get("state")) ?? "running");
  const showScenario = useCallback((value: VisualScenario) => {const url = new URL(location.href); url.searchParams.set("state", value); history.replaceState(null, "", url); setPhase(value);}, []);
  const turns = useMemo(() => {
    const params = new URLSearchParams(location.search);
    const rows = visualTurns(phase, started, params.has("code"));
    if (phase === "activity" && params.has("manyChanges")) {
      const tools = Array.from({length: 32}, (_, i) => ({name: "file_write", args: {path: `src/feature-${i}/index.ts`},
        done: true, status: "succeeded" as const, startedAtMs: started, ms: 1}));
      return rows.map(row => ({...row, tools}));
    }
    // The same receipts just before the run settles still attest to a running session.
    return phase === "activity" && params.has("openSession") ? rows.map(row => ({...row, status: "received" as const})) : rows;
  }, [phase, started]);
  const grouped = useFleetThreadEntries(turns, convertTurn);
  const fleetName = phase === "wake-up" ? "Merge watch" : phase === "activity" ? "Launch review" : phase === "error" ? "Deploy monitor" : "Release watch";
  const schedules = phase === "wake-up" ? [visualWakeup(started)] : [];
  const fleet = FleetDetailSchema.parse({...FLEET_DETAIL, name: fleetName, status: archived ? "archived" : "active", schedules,
    pending_approvals: !archived && phase === "completed" ? 1 : 0});
  const [sent, setSent] = useState<ThreadMessageLike[]>([]);
  const onNew = useCallback(async (message: AppendMessage) => {
    setSent(previous => [...previous, {id: `local-${previous.length}`, role: "user", content: [{type: "text", text: fleetMessageText(message)}], metadata: {custom: {[RENDER_KIND_KEY]: RENDER_KIND.TRIGGER, actor: `${ACTOR.STEER_PREFIX}fixture-owner`}}}]);
  }, []);
  const previews = useFleetUploadPreviews({workspaceId: WORKSPACE, fleetId: FLEET_ID, subject: "fixture-owner", turns, onNew});
  const messages = useMemo(() => [...(phase === "wake-up" || phase === "error" ? grouped.entries.map(grouped.convertEntry) : conversation(turns, started)), ...sent, ...previews.entries.map(entry => entry.message)], [turns, started, sent, previews.entries, phase, grouped.entries, grouped.convertEntry]);
  const runtime = useExternalStoreRuntime({ messages, isDisabled: archived, isRunning: !archived && phase === "running",
    convertMessage: (message: ThreadMessageLike) => message,
    onNew: previews.onNew, adapters: {attachments: previews.attachments},
    onCancel: async () => { showScenario("completed"); },
  });
  return <AppRouterContext value={router}><PathnameContext.Provider value={`/w/${WORKSPACE}/fleets/${FLEET_ID}`}><SearchParamsContext.Provider value={new URLSearchParams()}><TooltipProvider><ReviewChrome key={fleetName}>
    <div className="flex min-h-0 flex-1 flex-col">
      <div data-visual-controls="" className="fixed inset-x-0 top-0 z-50 flex h-11.5 items-center gap-sm overflow-x-auto whitespace-nowrap bg-surface-deep px-lg [&>button]:shrink-0 [&>span]:shrink-0">
        <span className="mr-auto text-eyebrow text-muted-foreground">Sample data · Design comparison</span>
        {VISUAL_SCENARIOS.map(value => <Button key={value} size="sm" variant={phase === value ? "secondary" : "ghost"} aria-pressed={phase === value} onClick={() => showScenario(value)}>{value === "empty" ? "Empty" : value === "running" ? "Working" : value === "completed" ? "Completed" : value === "activity" ? "Activity" : value === "wake-up" ? "Wake-up" : "Error"}</Button>)}
        <Button size="sm" variant="ghost" onClick={() => { document.documentElement.dataset.theme = document.documentElement.dataset.theme === "light" ? "dark" : "light"; }}>Theme</Button>
      </div>
      <FleetWorkspace account={OWN_ACCOUNT.account.tenant_id} workspace={WORKSPACE} fleet={fleet} models={[{...MODEL, label: "MiniMax M3"}]} viewer="fixture-owner">
      {archived ? <VisualLifecycleNotice outcome="archived" /> : null}
      <FleetHeader latestRun={latestFigures(turns)} workspaceId={WORKSPACE} fleet={fleet} />
      <AssistantRuntimeProvider runtime={runtime} config={FLEET_CHAT_CONFIG}><FleetScopeProvider workspaceId={WORKSPACE} fleetId={FLEET_ID}><SenderLabelProvider senderLabel={fleetName}><SenderNamesProvider names={senderNamesFrom("fixture-owner", [])}>
        <FleetDurableTaskProvider changeRepositories={phase === "activity" ? launchChangeRepositories(LAUNCH_REVIEW_ID, repositoryLabel) : undefined} files={phase === "activity" ? [{id: "brief", name: "launch-brief.md"}, {id: "reference", name: "mobile-reference.png"}] : previews.files} readOnly={archived} workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="fixture-owner" revision={VISUAL_SCENARIOS.indexOf(phase)} turns={turns} schedules={schedules} sources={{repositories: phase === "empty" || phase === "activity" || phase === "error" ? [] : ["agentsfleet/platform-images"], access: "write"}}
          approvals={{count: phase === "completed" ? 1 : 0, href: `/w/${WORKSPACE}/fleets/${FLEET_ID}#fleet-approvals`}}>
        <FleetConversationLayout work={<>
          <DurableTaskPanel approvalsInChat={params.has("approvalsInChat")} workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="fixture-owner" revision={VISUAL_SCENARIOS.indexOf(phase)} />
          {archived ? null : <><FleetListSections /><FleetNetworkSection /></>}
        </>}>
          <div className="flex min-h-0 flex-1 flex-col">
            <FleetThreadViewport archived={archived} modelLabel="MiniMax M3" turnsCount={messages.length}
              connectionStatus={params.has("reconnecting") ? CONNECTION_STATUS.RECONNECTING : CONNECTION_STATUS.LIVE}
              pending={[]} onRetry={() => {}} onResend={() => {}} onDismiss={() => {}} onRestored={() => {}} onDraft={() => {}} />
          </div>
        </FleetConversationLayout>
        </FleetDurableTaskProvider>
      </SenderNamesProvider></SenderLabelProvider></FleetScopeProvider></AssistantRuntimeProvider></FleetWorkspace>
    </div>
  </ReviewChrome></TooltipProvider></SearchParamsContext.Provider></PathnameContext.Provider></AppRouterContext>;
}

function ReviewChrome({ children }: { children: ReactNode }) {
  return <><style>{".app-shell{top:46px;height:calc(100dvh - 46px)}"}</style>
    <ShellFrame workspaces={[{id: WORKSPACE, name: "Release workspace", created_at: "2026-01-01T00:00:00Z", ...OWN_ACCOUNT}]}>
      <div data-fleet-workspace="" className="flex h-full min-h-0 flex-col">{children}</div>
    </ShellFrame>
  </>;
}

function conversation(turns: FleetTurn[], started: number): ThreadMessageLike[] {
  const turn = turns[0];
  if (!turn) return [];
  const actor = `${ACTOR.STEER_PREFIX}fixture-owner`;
  const answer = toReplyMessage(convertTurn(turn), turn, actor);
  if (turn.id === LAUNCH_REVIEW_ID) return launchReviewConversation(turn, answer, actor);
  const [intro, ...rest] = turn.reply.split("\n\n");
  return [
    {id: "request", role: "user", createdAt: new Date(started - 138_000),
      content: "Update the runner image using the release checklist. Run the scans, then ask me before publishing.",
      attachments: [{id: "sample-release-notes", type: "file", name: "release-notes.md", contentType: "text/markdown", status: {type: "complete"}, content: []}],
      metadata: {custom: {[RENDER_KIND_KEY]: RENDER_KIND.TRIGGER, actor}}},
    {...answer, content: [{type: "text", text: intro ?? ""}, ...replyParts(turn).filter(part => part.type !== "text"),
      ...(rest.length ? [{type: "text" as const, text: rest.join("\n\n")}] : [])]},
  ];
}
