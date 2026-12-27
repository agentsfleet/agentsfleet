import type { ThreadMessageLike } from "@assistant-ui/react";
import { AssistantRuntimeProvider, useExternalStoreRuntime } from "@assistant-ui/react";
import { AppRouterContext } from "next/dist/shared/lib/app-router-context.shared-runtime";
import { TooltipProvider } from "@agentsfleet/design-system";
import { SenderLabelProvider } from "@/components/domain/activity/messages/FleetMessageRow";
import { RENDER_KIND, RENDER_KIND_KEY } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { FleetThreadViewport } from "@/components/domain/conversation/thread/FleetThreadViewport";
import { CONNECTION_STATUS } from "@/components/domain/conversation/stream/useFleetTurnStream";
import { TaskRepliesEnabled } from "@/components/domain/tasks/TaskReply";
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

const reason = "Work is blocked because its run ended without a result: The goal check couldn’t finish because the run summary was cut off. Resume the task to try again from its last saved progress.";

function lintReply(stopped: boolean): ThreadMessageLike {
  return {
    id: "task-lint:reply",
    role: "assistant",
    createdAt: new Date("2026-12-06T12:01:00Z"),
    status: stopped ? {type: "incomplete", reason: "error"} : {type: "running"},
    content: [
      {type: "text", text: "Fixed 9 of 14 lint errors; next src/api.\n\ncontinuing"},
      {type: "tool-call", toolCallId: "lookup", toolName: "file_read", args: {path: "/workspace/old-report.md"},
        result: {status: "failed"}},
      {type: "tool-call", toolCallId: "plan", toolName: "update_plan", args: {plan: [
        {step: "Collect lint output", status: "completed"},
        {step: "Fix the remaining errors", status: stopped ? "completed" : "in_progress"},
      ]}, result: {status: "succeeded"}},
    ],
    metadata: {
      custom: {
        durableTaskId: DURABLE_TASK_IDS[0],
        durableTaskTitle: "lint-fixer",
        outcome: stopped ? reason : "",
        durableTaskActivity: {items: [{
          kind: "durable_task_transfer_progress",
          progress: {activity_id: DURABLE_TASK_IDS[0], durable_task_id: DURABLE_TASK_IDS[0], source_turn_id: null,
            operation: "capture", phase: stopped ? "saved" : "uploading", provider: null, model: null,
            completed: 1, total: 1, bytes: {acknowledged: 24, missing: 0, reused: 0}},
        }]},
      },
    },
  };
}

function taskMessages(stopped: boolean, replying: boolean): ThreadMessageLike[] {
  const messages: ThreadMessageLike[] = [{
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
  }, lintReply(stopped), {
    id: "task-tests:reply",
    role: "assistant",
    createdAt: new Date("2026-12-06T12:02:00Z"),
    content: "Published commit 2222222; waiting on ci/tests.",
    metadata: {
      custom: {
        durableTaskId: DURABLE_TASK_IDS[1],
        durableTaskTitle: "test-fixer",
      },
    },
  }];
  if (replying) {
    messages.push(
      {id: "aside:reply", role: "assistant", createdAt: new Date("2026-12-06T12:03:00Z"), content: "The weekly release is scheduled for Friday."},
      {id: "check:reply", role: "assistant", createdAt: new Date("2026-12-06T12:04:00Z"), content: "Two checks passed. Should I merge now?",
        metadata: {custom: {durableTaskId: DURABLE_TASK_IDS[1], durableTaskTitle: "test-fixer"}}});
  } else {
    messages.push({
      id: "question-turn:reply",
      status: {type: "complete", reason: "stop"},
      role: "assistant",
      content: [
        {type: "tool-call", toolCallId: "ask", toolName: "ask_user", args: {question: "Should lint-fixer upgrade eslint to v9 or pin v8?"}},
        {type: "text", text: "Should lint-fixer upgrade eslint to v9 or pin v8?"},
      ],
    });
  }
  return messages;
}

/** Fixture conversation with two task runs and either a follow-up or an inline question. */
export function TaskProgressFixture() {
  const params = new URLSearchParams(window.location.search);
  const replying = params.has("reply");
  const messages = taskMessages(params.has("stoppedRun"), replying);
  const runtime = useExternalStoreRuntime<ThreadMessageLike>({
    messages,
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
              <FleetDurableTaskProvider workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="fixture-owner" revision={0}
                approvals={replying ? undefined : { count: 1, href: "#fleet-approvals" }}>
                <TaskRepliesEnabled value={replying}>
                  <FleetConversationLayout work={<DurableTaskPanel workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="fixture-owner" revision={0} approvalsInChat />}>
                    <FleetThreadViewport
                      turnsCount={messages.length}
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
                </TaskRepliesEnabled>
              </FleetDurableTaskProvider>
            </SenderLabelProvider>
          </AssistantRuntimeProvider>
        </main>
      </TooltipProvider>
    </AppRouterContext>
  );
}
