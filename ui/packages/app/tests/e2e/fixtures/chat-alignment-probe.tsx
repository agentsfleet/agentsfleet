import {areas} from "./summary-data";
import {SummaryCase} from "./summary-cases";
import { useState, type ReactNode } from "react";
import { TooltipProvider } from "@agentsfleet/design-system";
import FleetRouteLoading from "@/app/(dashboard)/w/[workspaceId]/fleets/[id]/loading";
import { FleetThreadPanel } from "@/components/domain/conversation/thread/FleetThreadPanel";
import { FleetOpening } from "@/components/domain/conversation/thread/FleetOpening";
import { ShellFrame } from "@/components/layout/ShellFrame";
import { OWN_ACCOUNT } from "@/tests/helpers/workspace-fixtures";
import { PathnameContext, SearchParamsContext } from "next/dist/shared/lib/hooks-client-context.shared-runtime";
import { SenderNamesProvider } from "@/components/domain/shared/identity/SenderNames";
import { SenderLabelProvider } from "@/components/domain/activity/messages/FleetMessageRow";
import { senderNamesFrom } from "@/lib/turns/sender-names";
import { AssistantRuntimeProvider, useExternalStoreRuntime, type ThreadMessageLike } from "@assistant-ui/react";
import { AppRouterContext } from "next/dist/shared/lib/app-router-context.shared-runtime";
import { FleetHeader } from "@/app/(dashboard)/w/[workspaceId]/fleets/[id]/components/FleetHeader";
import { FleetConversationLayout } from "@/components/domain/shared/summary/FleetWorkSidebar";
import { FleetThreadViewport } from "@/components/domain/conversation/thread/FleetThreadViewport";
import { DurableTaskPanel } from "@/components/domain/tasks/TaskPanel";
import { CONNECTION_STATUS, type ConnectionStatus } from "@/components/domain/conversation/stream/useFleetTurnStream";
import { RENDER_KIND, RENDER_KIND_KEY } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { ACTOR } from "@/lib/turns/turn-summary";
import { CONTEXT_STATE } from "@/lib/context-progress";
import { AccessEntrySchema, FleetDetailSchema, FleetRepositorySchema, TriggerSchema } from "@/lib/api/fleet-detail";
import { ScheduleSchema } from "@/lib/api/schedule-types";
import { FLEET_DETAIL, WORKSPACE, FLEET_ID, SCHEDULE, TRIGGER_ID, TURN_ID } from "@/tests/helpers/fleet-fixtures";
import { FleetListsProvider } from "@/components/domain/fleet/FleetListsProvider";
import { FleetListSections } from "@/components/domain/fleet/FleetListSections";
import { FleetScopeProvider } from "@/components/domain/conversation/stream/FleetScope";
import { ChangesSummary } from "@/components/domain/conversation/summary/WorkContextSections";
import type { RecordedChange } from "@/components/domain/conversation/summary/recorded-changes";
import { FLEET_CHAT_CONFIG } from "@/components/domain/activity/tools/FleetToolRegistry";
import { toReplyMessage } from "@/components/domain/activity/replies/fleetReplyMessage";
import { rowToTurn } from "@/lib/streaming/fleet-stream-row";
import { row } from "@/tests/helpers/fleet-stream-fixtures";
import { catalogToolCases, linkwardenToolCases, savedToolTrace } from "../../../../../../tests/fixtures/fleet-tool-cases";

import { titleComparisonTrace } from "@/tests/helpers/subagent-title-comparison";

const router = {bfcacheId: "visual-fixture", back() {}, forward() {}, refresh() {}, push() {}, replace() {}, async prefetch() {}};
const exchanges = [
  ["What is happening with the Linkwarden repair?", "The selected run failed its callback regression. I’m inspecting the recorded failure before changing the source."],
  ["Use that run and attempt. Keep the existing assertions.", "I’ll keep the repair within the reviewed repository and preserve the regression assertions."],
  ["Require passing checks before marking the repair done.", "The completion criterion will require passing checks on the proposed revision. Jev evaluates the recorded evidence against that criterion."],
  ["Remember to link the evidence in every report.", "I pinned that, so every later run starts with it. You can remove it under Remembers."],
  ["Show me the durable task and its progress.", "Summary shows the saved objective, criteria and recorded progress. You can keep chatting while the fleet works."],
];
const history: ThreadMessageLike[] = exchanges.flatMap(([question, answer], index) => [
  {id: `operator-${index}`, role: "user", content: question ?? "", metadata: {custom: {[RENDER_KIND_KEY]: RENDER_KIND.TRIGGER, actor: `${ACTOR.STEER_PREFIX}fixture-owner`}}},
  {id: `reply-${index}`, role: "assistant", content: answer ?? ""},
]);
const geometryMessages: ThreadMessageLike[] = [
  {id: "geometry-ask", role: "user", content: "Check the restoration.\nKeep the digest file.\n\n1. Compare the listing.\n   Save the result.\n2. Run the test.  \n   Save its output.",
    metadata: {custom: {[RENDER_KIND_KEY]: RENDER_KIND.TRIGGER, actor: `${ACTOR.STEER_PREFIX}fixture-owner`}}},
  {id: "geometry-reply", role: "assistant", content: [
    {type: "text", text: "The restored files matched."},
    {type: "tool-call", toolName: "shell", toolCallId: "f1:0", args: {command: "pnpm test -- title-regression"},
      result: {status: "succeeded", exitCode: 1, outputHead: "FAIL  title regression\nExpected the saved title to round-trip unchanged.\n1 test failed"}},
    {type: "tool-call", toolName: "shell", toolCallId: "f1:1", args: {command: "pnpm test -- title-regression --runInBand"},
      result: {status: "succeeded", exitCode: 0, callId: "f1:1", outputHead: "one\ntwo\nthree", outputLineCount: 5}},
    {type: "text", text: "The title regression passed on retry."},
  ]},
];
const geometryAccess = [{
  restriction_id: null, namespace: "vault", resource_type: "app", name: "github", label: "GitHub",
  host: null, status: "allowed" as const, pending_gate_id: null, restricted_at: null,
}];
const geometryRepositories = [{
  id: "0199a801-1000-7000-8000-0000000000e9", provider: "github", repository: "agentsfleet/linkwarden",
  base_branch: "main", created_at: "2026-11-24T10:00:00Z",
}];
const SCALE_PATCHES: ThreadMessageLike = {
  id: "scale-patches", role: "assistant", content: Array.from({length: 100}, (_, index) => ({
    type: "tool-call", toolName: "apply_patch", toolCallId: `patch-${index}`,
    args: {patch: `*** Begin Patch\n*** Add File: notes-${index}.txt\n+note-${index}\n*** End Patch`},
    result: {status: "succeeded"},
  })),
};
const SCALE_CHANGES: readonly RecordedChange[] = Array.from({length: 240}, (_, index) => ({
  path: index === 0 ? `src/${"deeply-nested-package/".repeat(12)}receipt-0.ts` : `src/receipt-${index}.ts`,
  running: false, lines: {kind: "complete", added: 1, removed: 0},
}));

const recoveryActivity = {items: (["preparing", "scanning", "verifying", "saved"] as const).map((phase, index) => ({
  kind: "durable_task_transfer_progress" as const, progress: {activity_id: FLEET_ID, durable_task_id: null, source_turn_id: null,
    operation: "capture" as const, phase, provider: null, model: null, completed: index === 3 ? 128 : 0, total: null},
}))};

function toolReceiptTurn(scenario: string, longLabels: boolean) {
  if (scenario === "restore") {
    const plan = [
      {step: "Restore workspace", status: "completed"},
      {step: "Verify title", status: "completed"},
      {step: longLabels ? "Verify the restored workspace against the last successful deployment" : "Waiting for CI", status: "in_progress"},
    ];
    const tools = savedToolTrace([
      ...linkwardenToolCases.map(tool => {
        if (!longLabels) return tool;
        if (tool.name === "run_command") return {...tool, arguments: {...tool.arguments,
          command_line: "pnpm test --filter linkwarden --runInBand tests/restore/title-regression.test.ts"}};
        if (tool.name === "file_write") return {...tool, changes: [{path: "workspace-restoration-verification-report.md", added: 2, removed: 0}]};
        return tool;
      }),
      {name: "spawn", label: "Verify", arguments: {task: longLabels ? "Review the restored workspace against the deployment audit log" : "Workspace verifier"}, output: ['{"child_id":7}']},
      {name: "wait_agent", label: "Verify", arguments: {child_id: 7}, output: ['{"status":"done","answer":"Verified"}']},
      {name: "update_plan", label: "Update plan", arguments: {plan}, output: ["Updated"]},
    ]);
    return rowToTurn(row({turn_id: TURN_ID, fleet_id: FLEET_ID, workspace_id: WORKSPACE, tool_calls: tools, wall_ms: 3000, response_text: "The workspace matched."}));
  }
  if (scenario === "mcp") return rowToTurn(row({tool_calls: savedToolTrace([
    {name: "tool_search", label: "Search tools", arguments: {query: "issues"}, output: ["mcp__linear__list_issues: List issues", "These tools are offered from your next step."]},
    {name: "mcp__linear__list_issues", label: "List issues", arguments: {query: "regression", headers: {"Authorization": "sensitive-fixture"}}, output: ['{"title":"Restore check"}']},
  ]), wall_ms: 300, response_text: "Found the issue."}));
  const tools = scenario === "linkwarden" ? linkwardenToolCases : catalogToolCases;
  const record = row({tool_calls: scenario === "title-comparison" ? titleComparisonTrace()
    : scenario === "title-code" ? titleComparisonTrace("Check `Research: notes`.") : savedToolTrace(tools), wall_ms: 3_000, response_text: "The recorded results are ready to review."});
  return scenario === "linkwarden" ? {...rowToTurn(record), durableTaskActivity: recoveryActivity} : rowToTurn(record);
}

/** Production header, transcript, composer and task reader; only API data is simulated. */
export function ChatAlignmentFixture() {
  const query = new URLSearchParams(location.search);
  const geometry = query.has("geometry");
  const scaleWork = query.has("scaleWork");
  const toolCases = query.get("toolCases");
  const compact = query.has("compactSummary");
  const longLabels = query.has("longLabels");
  const triggers = longLabels ? [{
    id: TRIGGER_ID, kind: "webhook", source: "production-deployment-verification",
    url: "https://api.example.test/v1/webhooks/fleet/production-deployment-verification", created_at: "2026-11-24T10:00:00Z",
  }] : [];
  const access = longLabels ? [
    {...geometryAccess[0]!, label: "GitHub Enterprise Cloud for the engineering organization", host: "api.github.com"},
    {...geometryAccess[0]!, name: "observability", namespace: "mcp", resource_type: "mcp", label: "Production observability and incident response tools"},
  ] : geometryAccess;
  const repositories = compact ? [...geometryRepositories,
    {...geometryRepositories[0]!, id: "0199a801-1000-7000-8000-0000000000ec", repository: "agentsfleet/platform-observability-dashboard"}]
    : query.has("longScope")
    ? [
        ...geometryRepositories,
        {id: "0199a801-1000-7000-8000-0000000000ea", provider: "github", repository: "agentsfleet/repository-with-a-long-name", base_branch: null, created_at: "2026-11-24T10:00:00Z"},
        {id: "0199a801-1000-7000-8000-0000000000eb", provider: "github", repository: "agentsfleet/another-repository-with-a-long-name", base_branch: "develop", created_at: "2026-11-24T10:00:00Z"},
      ]
    : toolCases === "linkwarden"
      ? []
      : geometryRepositories;
  const schedules = toolCases === "restore" ? [ScheduleSchema.parse({
    ...SCHEDULE, cron: longLabels ? "30 12 * * 1-5" : "30 12 * * *", timezone: "UTC",
    description: longLabels ? "Every weekday at 12:30 PM after the European deployment" : "Daily check",
    message: "Verify the restored workspace and report the deployment status.", next_run_at: "2026-12-08T12:30:00Z",
  })] : [];
  const [receiptTurns] = useState(() => {
    if (compact) return [{...rowToTurn(row({response_text: "I updated the restore path and added regression tests."})), tools: [
      {name: "apply_patch", args: {}, startedAtMs: 0, ms: 20, done: true, status: "succeeded" as const, changes: [
        {path: "tests/restore.test.ts", added: 12, removed: 0}, {path: "src/restore.ts", added: 6, removed: 4},
      ]},
    ]}];
    return toolCases ? [toolReceiptTurn(toolCases, longLabels)] : [];
  });
  const scenario = query.get("summaryCase");
  const [messages, setMessages] = useState(() => Number(scenario) > 0 ? [toReplyMessage({id: TURN_ID, role: "assistant", content: []},
    rowToTurn(row({turn_id: TURN_ID, fleet_id: FLEET_ID, workspace_id: WORKSPACE, tool_calls: savedToolTrace([{
      name: "update_plan", label: "Migration plan", output: ["Updated"],
      arguments: {plan: Array.from({length: Number(scenario)}, (_, i) => ({
        step: "Verify " + areas[i] + " compatibility", status: i === 0 ? "in_progress" : "pending",
      }))},
    }])})))] : query.has("tasks") ? [{
    id: "tasks", role: "assistant" as const, content: [
      "- [x] Completed", "  - [ ] A longer nested task that wraps across several lines on a phone",
      "  - A plain nested bullet", "- A plain bullet", "- [X] Checked", "",
      "1. [ ] Ordered", "2. A numbered sibling", "", "3. [x] Loose", "", "   Another paragraph",
    ].join("\n"),
  }] : query.has("emptyChat") ? [] : toolCases ? receiptTurns.map(turn => toReplyMessage({id: turn.id, role: "assistant", content: []}, turn)) : scaleWork ? [SCALE_PATCHES] : query.has("scale")
    ? Array.from({length: query.get("scale") === "long" ? 25 : 5}, (_, batch) => history.map(message => ({...message, id: `${batch}-${message.id}`}))).flat()
    : geometry ? geometryMessages : history);
  const [connectionStatus, setConnectionStatus] = useState<ConnectionStatus>(() => query.has("offline") ? CONNECTION_STATUS.OFFLINE :
    query.has("connecting") ? CONNECTION_STATUS.CONNECTING : CONNECTION_STATUS.LIVE);
  const runtime = useExternalStoreRuntime({messages, convertMessage: (message: ThreadMessageLike) => message,
    onNew: async message => {setMessages(previous => [...previous, {id: `sent-${previous.length}`, role: "user", content: message.content,
      metadata: {custom: {[RENDER_KIND_KEY]: RENDER_KIND.TRIGGER, actor: `${ACTOR.STEER_PREFIX}fixture-owner`}}}]);}});
  const work = scenario ? <SummaryCase scenario={scenario} /> : scaleWork ? <ChangesSummary changes={SCALE_CHANGES} /> : <DurableTaskPanel lists={geometry ? <FleetListSections workspace={WORKSPACE} /> : null} workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="fixture-owner" revision={0} turns={receiptTurns}
    sources={{repositories: compact ? [] : geometry ? ["agentsfleet/linkwarden", "agentsfleet/docs"] : ["agentsfleet/linkwarden"], access: "write"}} />;
  return <AppRouterContext value={router}><ChatFixtureShell>
    {connectionStatus === CONNECTION_STATUS.CONNECTING && <button className="fixed top-0 right-0 z-50" onClick={() => setConnectionStatus(CONNECTION_STATUS.LIVE)}>Connect stream</button>}
    <FleetThreadPanel>
    <FleetScopeProvider workspaceId={WORKSPACE} fleetId={FLEET_ID}>
    <AssistantRuntimeProvider runtime={runtime} config={toolCases ? FLEET_CHAT_CONFIG : undefined}><FleetConversationLayout work={geometry
      ? <FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={{
          schedules, triggers: TriggerSchema.array().parse(triggers),
          access: AccessEntrySchema.array().parse(access), repositories: FleetRepositorySchema.array().parse(repositories),
        }}>{work}</FleetListsProvider>
      : work}>
      <FleetThreadViewport modelLabel="MiniMax M3.1 Flash" turnsCount={messages.length} connectionStatus={connectionStatus}
        pending={[]} onRetry={() => setConnectionStatus(CONNECTION_STATUS.LIVE)} onResend={() => {}} onDismiss={() => {}} onRestored={() => {}} onDraft={() => {}} />
    </FleetConversationLayout></AssistantRuntimeProvider></FleetScopeProvider>
    </FleetThreadPanel>
  </ChatFixtureShell></AppRouterContext>;
}


const OWNER = {[RENDER_KIND_KEY]: RENDER_KIND.TRIGGER, actor: `${ACTOR.STEER_PREFIX}fixture-owner`};
const SAMPLE_AT = new Date();
const SAMPLE: ThreadMessageLike[] = [
  {id: "sample-request", role: "user", createdAt: SAMPLE_AT, content: "Investigate the failing test and explain the evidence.", metadata: {custom: OWNER}},
  {id: "sample-answer", role: "assistant", createdAt: SAMPLE_AT, content: "The request has an owner. Switching conversations cancels its stream.\n\n- Stop closes the active reader.\n- Retry preserves the request identity.\n- The evidence stays with this conversation."},
];

/** A short fleet conversation beside its Summary: production thread, composer and task reader over sample turns. */
export function FleetSampleFixture() {
  const [messages] = useState(SAMPLE);
  const runtime = useExternalStoreRuntime({messages, convertMessage: (message: ThreadMessageLike) => message, onNew: async () => {}});
  return <AppRouterContext value={router}><PathnameContext value={`/w/${WORKSPACE}/fleets/${FLEET_ID}`}><SearchParamsContext value={new URLSearchParams()}>
    <TooltipProvider><SenderLabelProvider senderLabel="ci-repairer"><SenderNamesProvider names={senderNamesFrom("fixture-owner", [])}>
      <main className="flex h-dvh flex-col bg-background text-foreground">
        <p className="px-xl py-sm text-eyebrow text-muted-foreground">Sample data · Chat component review</p>
        <AssistantRuntimeProvider runtime={runtime}><FleetConversationLayout work={<DurableTaskPanel workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="fixture-owner" revision={0} sources={{repositories: ["linkwarden/linkwarden"], access: "write"}} />}>
          <FleetThreadViewport modelLabel="MiniMax M3.1 Flash" turnsCount={messages.length} connectionStatus={CONNECTION_STATUS.LIVE}
            pending={[]} onRetry={() => {}} onResend={() => {}} onDismiss={() => {}} onRestored={() => {}} onDraft={() => {}} />
        </FleetConversationLayout></AssistantRuntimeProvider>
      </main>
    </SenderNamesProvider></SenderLabelProvider></TooltipProvider>
  </SearchParamsContext></PathnameContext></AppRouterContext>;
}

/** A fleet's reply before its answer: queued, working, compacting its context, or thinking. */
export function LoadingReplyFixture({state}: {state: string}) {
  const reply: ThreadMessageLike = {id: "loading-reply", role: "assistant", createdAt: SAMPLE_AT, status: {type: "running"},
    content: state === "thinking" ? [{type: "reasoning", text: "Reading the failing test before changing the source."}] : [],
    metadata: {custom: {queued: state === "queued",
      ...(state === "compacting" ? {contextProgress: {generation: 1, state: CONTEXT_STATE.summarizing}} : {})}}};
  const [messages] = useState<ThreadMessageLike[]>(() => [SAMPLE[0] ?? reply, reply]);
  const runtime = useExternalStoreRuntime({messages, isRunning: true, convertMessage: (message: ThreadMessageLike) => message, onNew: async () => {}});
  return <SenderLabelProvider senderLabel="ci-repairer"><SenderNamesProvider names={senderNamesFrom("fixture-owner", [])}>
    <main className="flex h-dvh flex-col bg-background text-foreground">
      <AssistantRuntimeProvider runtime={runtime}>
        <FleetThreadViewport modelLabel="MiniMax M3.1 Flash" turnsCount={messages.length} connectionStatus={CONNECTION_STATUS.LIVE}
          pending={[]} onRetry={() => {}} onResend={() => {}} onDismiss={() => {}} onRestored={() => {}} onDraft={() => {}} />
      </AssistantRuntimeProvider>
    </main>
  </SenderNamesProvider></SenderLabelProvider>;
}

/** Render the production shell; only identity and API data are supplied by fixtures. */
function ChatFixtureShell({children}: {children: ReactNode}) {
  const query = new URLSearchParams(location.search);
  const [step, setStep] = useState(query.has("opening") ? 0 : 2);
  const name = query.get("toolCases") === "restore" ? "Restore and verify" : "ci-repairer";
  const exhausted = query.has("exhausted");
  const path = query.has("secrets") ? "secrets" : `fleets/${FLEET_ID}`;
  return <PathnameContext value={`/w/${WORKSPACE}/${path}`}><SearchParamsContext value={new URLSearchParams()}>
    {step < 2 && <button className="fixed top-0 right-0 z-50" onClick={() => setStep(step + 1)}>Advance opening</button>}
    <TooltipProvider><ShellFrame billing={{balance_nanos: exhausted ? "0" : "5000000000", is_exhausted: exhausted, exhausted_at: exhausted ? SAMPLE_AT.toISOString() : null, updated_at: "2026-01-01T00:00:00Z"}} workspaces={[{id: WORKSPACE, name: "Release workspace", created_at: "2026-01-01T00:00:00Z", ...OWN_ACCOUNT}]}>
      <SenderLabelProvider senderLabel={name}><SenderNamesProvider names={senderNamesFrom("fixture-owner", [])}>
        {step === 0 ? <FleetRouteLoading /> : <div data-fleet-workspace className="flex h-full min-h-0 flex-col">
          <FleetHeader workspaceId={WORKSPACE} fleet={{...FleetDetailSchema.parse({...FLEET_DETAIL, name, status: "active"}), schedules: []}} />
          {step === 1 ? <FleetOpening /> : children}
        </div>}
      </SenderNamesProvider></SenderLabelProvider>
    </ShellFrame></TooltipProvider>
  </SearchParamsContext></PathnameContext>;
}
