import type { ThreadMessageLike } from "@assistant-ui/react";
import { AssistantRuntimeProvider, useExternalStoreRuntime } from "@assistant-ui/react";
import { AppRouterContext } from "next/dist/shared/lib/app-router-context.shared-runtime";
import { TooltipProvider } from "@agentsfleet/design-system";
import { SenderLabelProvider } from "@/components/domain/activity/messages/FleetMessageRow";
import { RENDER_KIND, RENDER_KIND_KEY } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { FleetThreadViewport } from "@/components/domain/conversation/thread/FleetThreadViewport";
import { CONNECTION_STATUS } from "@/components/domain/conversation/stream/useFleetTurnStream";
import { DurableTaskPanel } from "@/components/domain/tasks/TaskPanel";
import { FleetConversationLayout } from "@/components/domain/shared/summary/FleetWorkSidebar";
import { FleetDurableTaskProvider } from "@/components/domain/tasks/FleetTaskProvider";
import { ACTOR } from "@/lib/turns/turn-summary";
import { FLEET_ID, WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { DURABLE_TASK_IDS } from "@/tests/helpers/task-reads";

const router = {
  bfcacheId: "task-progress",
  back() {},
  forward() {},
  refresh() {},
  push() {},
  replace() {},
  async prefetch() {},
};

const MESSAGES: ThreadMessageLike[] = [
  {
    id: "steer-1",
    role: "user",
    createdAt: new Date("2026-12-06T12:00:00Z"),
    content: "Fix the lint errors and flaky checkout tests on PR #88.",
    metadata: {
      custom: {
        [RENDER_KIND_KEY]: RENDER_KIND.TRIGGER,
        actor: `${ACTOR.STEER_PREFIX}fixture-owner`,
      },
    },
  },
  {
    id: "task-lint:reply",
    role: "assistant",
    createdAt: new Date("2026-12-06T12:01:00Z"),
    content: "Fixed 9 of 14 lint errors; next src/api.\n\ncontinuing",
    metadata: {
      custom: {
        durableTaskId: DURABLE_TASK_IDS[0],
        durableTaskTitle: "lint-fixer",
        durableTaskState: "running",
      },
    },
  },
  {
    id: "task-tests:reply",
    role: "assistant",
    createdAt: new Date("2026-12-06T12:02:00Z"),
    content: "Published commit 2222222; waiting on ci/tests.",
    metadata: {
      custom: {
        durableTaskId: DURABLE_TASK_IDS[1],
        durableTaskTitle: "test-fixer",
        durableTaskState: "waiting",
      },
    },
  },
  {
    id: "question-turn:reply",
    status: {type: "complete", reason: "stop"},
    role: "assistant",
    content: [
      {type: "tool-call", toolCallId: "ask", toolName: "ask_user", args: {question: "Should lint-fixer upgrade eslint to v9 or pin v8?"}},
      {type: "text", text: "Should lint-fixer upgrade eslint to v9 or pin v8?"},
    ],
  },
];

/** Fixture conversation with two task runs and an inline question card. */
export function TaskProgressFixture() {
  const runtime = useExternalStoreRuntime<ThreadMessageLike>({
    messages: MESSAGES,
    convertMessage: (message) => message,
    onNew: async () => {},
  });
  return (
    <AppRouterContext value={router}>
      <TooltipProvider>
        <main className="flex h-dvh flex-col bg-background text-foreground">
          <header className="shrink-0 border-b border-border px-xl py-lg">
            <h1 className="font-semibold">Task progress conversation</h1>
          </header>
          <AssistantRuntimeProvider runtime={runtime}>
            <SenderLabelProvider senderLabel="ci-repairer">
              <FleetDurableTaskProvider
                workspaceId={WORKSPACE}
                fleetId={FLEET_ID}
                subject="fixture-owner"
                revision={0}
                approvals={{ count: 1, href: "#fleet-approvals" }}
              >
                <FleetConversationLayout work={<DurableTaskPanel workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="fixture-owner" revision={0} approvalsInChat />}>
                <FleetThreadViewport
                  turnsCount={MESSAGES.length}
                  connectionStatus={CONNECTION_STATUS.LIVE}
                  pending={[]}
                  onRetry={() => {}}
                  onResend={() => {}}
                  onDismiss={() => {}}
                  onRestored={() => {}}
                  onDraft={() => {}}
                  modelLabel="Selected coding model"
                />
                </FleetConversationLayout>
              </FleetDurableTaskProvider>
            </SenderLabelProvider>
          </AssistantRuntimeProvider>
        </main>
      </TooltipProvider>
    </AppRouterContext>
  );
}
