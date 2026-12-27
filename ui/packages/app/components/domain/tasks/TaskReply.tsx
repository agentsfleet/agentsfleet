"use client";

import { createContext, use } from "react";
import { Button } from "@agentsfleet/design-system";
import { ChatCircleTextIcon } from "@phosphor-icons/react/ssr";
import { DurableTaskId } from "@/lib/api/tasks";
import { taskQuote } from "@/lib/task-quote";
import { useQuoteReply } from "../shared/chat/ChatQuote";
import { useFleetTask } from "./FleetTaskProvider";

type Props = {taskId: string; title: string; messageId?: string};

export const TaskRepliesEnabled = createContext(false);

export function useCurrentTask(id: string | undefined) {
  const {read, task, current} = useFleetTask(id);
  if (read?.resource.kind === "ready" && current && task?.status !== "done" && task?.status !== "cancelled") return task;
}

export function TaskReplyButton(props: Props) {
  const task = useCurrentTask(props.taskId);
  return use(TaskRepliesEnabled) && task ? <Reply {...props} /> : null;
}

function Reply({taskId, title, messageId}: Props) {
  const reply = useQuoteReply(taskQuote({id: DurableTaskId.parse(taskId), title}, messageId));
  return <Button type="button" aria-description={title} variant="link" size="compact" className="px-0" {...reply}>
    <ChatCircleTextIcon aria-hidden="true" />Reply to task
  </Button>;
}
