import type { MessageState } from "@assistant-ui/react";
import type { PlanStep } from "./tool-call-shape";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";
import { readToolResult } from "../../replies/fleetReplyMessage";
import { toolCopy } from "../copy/tool-call-copy";
import { TOOL_BODY, TOOL_NAME } from "./tool-call-shape";
import { isSubagentTool, recordAgent, type ProgressAgent } from "./subagent-receipt";

type Plan = {explanation: string | null; steps: readonly PlanStep[]};
const progressByContent = new WeakMap<MessageState["content"], ReturnType<typeof projectRunProgress>>();

/** Plans and agent IDs belong to one run's reply. Unconfirmed calls stay in the tool trace. */
export function readRunProgress(content: MessageState["content"]) {
  const stored = progressByContent.get(content);
  if (stored) return stored;
  const progress = projectRunProgress(content);
  progressByContent.set(content, progress);
  return progress;
}

function projectRunProgress(content: MessageState["content"]) {
  let plan: Plan | undefined;
  let planIndex = -1;
  let agentsIndex = -1;
  let toolCount = 0;
  const activeIndices: number[] = [];
  const agents = new Map<number, ProgressAgent>();
  for (const [index, part] of content.entries()) {
    if (part.type !== "tool-call") continue;
    toolCount++;
    if (part.result === undefined) activeIndices.push(index);
    if (part.toolName !== TOOL_NAME.UPDATE_PLAN && !isSubagentTool(part.toolName)) continue;
    const result = readToolResult(part.result);
    if (result?.status !== TOOL_CALL_STATUS.SUCCEEDED) continue;
    if (part.toolName === TOOL_NAME.UPDATE_PLAN) {
      const {body} = toolCopy(part.toolName, part.args);
      const requested = part.args.plan;
      if (body.kind === TOOL_BODY.PLAN && Array.isArray(requested) && requested.length === body.steps.length) {
        plan = body.steps.length > 0 ? body : undefined;
        if (!plan) planIndex = -1;
        else if (planIndex < 0) planIndex = index;
      }
    } else {
      recordAgent(agents, part.toolName, part.args, result.outputHead ?? result.outputTail, result.outputTail, result.callId);
      if (agentsIndex < 0 && agents.size) agentsIndex = index;
    }
  }
  return {plan, planIndex, agents: [...agents.values()], agentsIndex, toolCount, activeIndices,
    currentStep: plan?.steps.find(step => step.status === "in_progress"),
    completedSteps: plan?.steps.filter(step => step.status === "completed").length ?? 0};
}
