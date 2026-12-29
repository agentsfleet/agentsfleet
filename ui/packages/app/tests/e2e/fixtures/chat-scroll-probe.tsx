import type { AppendMessage, ThreadMessageLike } from "@assistant-ui/react";
import { RENDER_KIND_KEY, RENDER_KIND } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { ACTOR } from "@/lib/turns/turn-summary";
import { fleetMessageText } from "@/lib/chat-message-text";
import { AssistantRuntimeProvider, useExternalStoreRuntime } from "@assistant-ui/react";
import { useEffect, useState } from "react";
import { FleetThreadViewport } from "@/components/domain/conversation/thread/FleetThreadViewport";
import { toReplyMessage } from "@/components/domain/activity/replies/fleetReplyMessage";
import { FLEET_CHAT_CONFIG } from "@/components/domain/activity/tools/FleetToolRegistry";
import { launchReviewTurn } from "./launch-review-activity";
import { CONNECTION_STATUS, convertTurn, type FleetTurn } from "@/components/domain/conversation/stream/useFleetTurnStream";

const OWNER = {[RENDER_KIND_KEY]: RENDER_KIND.TRIGGER, actor: `${ACTOR.STEER_PREFIX}fixture-owner`};
// `?tall=17,18` makes those answers taller than a settled row's layout placeholder.
const query = new URLSearchParams(location.search);
const TALL = new Set((query.get("tall") ?? "").split(","));
const LARGE = query.has("large");

function recordedReply(index: number, short: string) {
  if (!LARGE) return short;
  const evidence = "The callback regression reproduces with the saved configuration. The latest result and source are linked together so the next reviewer can confirm the observation against the same revision.";
  return [
    `## Repair evidence ${index}\n\n${evidence}`,
    `- [x] Preserve the draft\n- [ ] Verify the ~~older~~ **current** result\n\n${evidence}`,
    `| Check | Result |\n| :--- | ---: |\n| Callback | 24 passed |\n\n${evidence}`,
    "```ts\nconst result = readSavedEvidence();\n```\n\n" + evidence,
  ].join("\n\n");
}
const HISTORY: ThreadMessageLike[] = Array.from({length: 20}, (_, index) => [
  {id: `question-${index}`, role: "user" as const, content: `Explain repair step ${index + 1}.`, metadata: {custom: OWNER}},
  {id: `answer-${index}`, role: "assistant" as const, content: TALL.has(String(index))
    ? Array.from({length: 30}, (_, line) => `Step ${index + 1} evidence ${line + 1}: the callback repair holds.`).join("\n\n")
    : recordedReply(index + 1, `Recorded progress ${index + 1}. The callback repair is being checked against the saved regression.`)},
]).flat();
const REPLY_LINE = "Streamed evidence: the callback regression is still running.\n\n";

/** Exercise real chat scrolling while only the incoming turn boundary is simulated. */
function withTools(sets: number) {
  const review = launchReviewTurn(Date.now());
  const tools = Array.from({length: sets}, (_, batch) => (review.tools ?? []).map((tool, index) =>
    ({...tool, callId: `review-${batch}-${index}`}))).flat();
  // Answer chunks replace the turn but leave its completed calls untouched.
  return (message: ThreadMessageLike): ThreadMessageLike => {
    if (message.status?.type !== "running" || typeof message.content !== "string") return message;
    const turn: FleetTurn = {...review, id: message.id ?? review.id, tools, status: "received",
      reasoning: "Reviewing the launch page.", reply: message.content};
    return toReplyMessage(convertTurn(turn), turn);
  };
}

const asThreadMessage = query.has("tools") ? withTools(query.get("tools") === "many" ? 5 : 1)
  : (message: ThreadMessageLike) => message;

export function ChatScrollFixture() {
  const [messages, setMessages] = useState(HISTORY);
  const [running, setRunning] = useState(false);
  useEffect(() => {
    const receive = () => setMessages(previous => [...previous, {
      id: `progress-${previous.length}`, role: "assistant",
      content: recordedReply(previous.length, "New recorded update: the callback regression is still running. Its result has not been confirmed."),
    }]);
    // One streamed chunk onto the reply this tab's send opened.
    const chunk = (event: Event) => {
      const text = event instanceof CustomEvent && typeof event.detail === "string" ? event.detail : REPLY_LINE;
      setMessages(previous => previous.map((message, index) =>
        index === previous.length - 1 && typeof message.content === "string" ? {...message, content: message.content + text} : message));
    };
    window.addEventListener("fixture:progress", receive);
    window.addEventListener("fixture:chunk", chunk);
    return () => {
      window.removeEventListener("fixture:progress", receive);
      window.removeEventListener("fixture:chunk", chunk);
    };
  }, []);
  const runtime = useExternalStoreRuntime({messages, isRunning: running,
    convertMessage: asThreadMessage, onNew: async (message: AppendMessage) => {
      setMessages(previous => [...previous,
        {id: `sent-${previous.length}`, role: "user", content: fleetMessageText(message), metadata: {custom: OWNER}},
        {id: `sent-${previous.length}:reply`, role: "assistant", content: "", status: {type: "running"}}]);
      setRunning(true);
    }});
  return <main className="flex h-dvh flex-col bg-background text-foreground">
    <AssistantRuntimeProvider runtime={runtime} config={FLEET_CHAT_CONFIG}>
      <FleetThreadViewport turnsCount={messages.length} connectionStatus={CONNECTION_STATUS.LIVE}
        pending={[]} onRetry={() => {}} onResend={() => {}} onDismiss={() => {}}
        onRestored={() => {}} onDraft={() => {}} />
    </AssistantRuntimeProvider>
  </main>;
}
