import type { ThreadMessageLike } from "@assistant-ui/react";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { RENDER_KIND, RENDER_KIND_KEY } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { activityTracePart, recordedActivityTrace } from "@/components/domain/activity/replies/fleet-activity-trace";
import { LAUNCH_REPLIES, LAUNCH_REQUEST } from "./launch-review-activity";

export const LAUNCH_UPLOADS = [
  {id: "launch-brief", name: "launch-brief.md", media_type: "text/markdown", size_bytes: 1024},
  {id: "mobile-reference", name: "mobile-reference.png", media_type: "image/png", size_bytes: 4182},
];

/** Durable turns have one reply string. Only this example supplies prose boundaries and a named responsive-check result. */
export function launchReviewConversation(turn: FleetTurn, answer: ThreadMessageLike, actor: string): ThreadMessageLike[] {
  const trace = recordedActivityTrace(turn);
  const integration = trace.findIndex(row => row.kind === "integration");
  const checks = turn.tools?.find(tool => tool.name === "run_command" && tool.args?.command_line === "bun run test:responsive");
  const layout = checks?.done && checks.status === "succeeded" && checks.exitCode === 0 && checks.outputHead
    ? [{kind: "check" as const, label: "Checked desktop and mobile layouts", detail: checks.outputHead}] : [];
  const raw = typeof answer.content === "string" ? [] : answer.content.filter(part => part.type === "tool-call");
  return [
    {id: "launch-request", role: "user", createdAt: turn.createdAt, content: LAUNCH_REQUEST,
      metadata: {custom: {[RENDER_KIND_KEY]: RENDER_KIND.TRIGGER, actor, uploads: LAUNCH_UPLOADS}}},
    {...answer, content: [{type: "text", text: LAUNCH_REPLIES[0]}, activityTracePart(trace.slice(0, integration)),
      {type: "text", text: LAUNCH_REPLIES[1]}, activityTracePart([...trace.slice(integration), ...layout]),
      {type: "text", text: LAUNCH_REPLIES[2]}, ...raw]},
  ];
}
