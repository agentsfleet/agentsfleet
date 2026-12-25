import { ev, mockStream, renderThread as renderToolThread } from "./fleet-thread/harness";
import { fireEvent, screen } from "@testing-library/react";
import type { LiveFrame, SavedToolCall } from "@/lib/api/turns";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { applyLiveFrame } from "@/lib/streaming/fleet-stream-frames";
import { rowToTurn, type FleetToolCall, type FleetTurn, type FleetTurnStatus } from "@/lib/streaming/fleet-stream-row";
import { row } from "@/tests/helpers/fleet-stream-fixtures";
import { TOOL_NAME } from "@/components/domain/activity/tools/presentation/tool-call-shape";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";

// Pin the public action wording independently of the presenter.
export const HEADERS: ReadonlyArray<readonly [FleetToolCall["name"], FleetToolCall["args"], string, string]> = [
  [TOOL_NAME.FILE_WRITE, {path: "/workspace/notes.md", content: "a\nb\n"}, "Writing file notes.md", "Wrote file notes.md"],
  [TOOL_NAME.HTTP_REQUEST, {method: "POST", url: "https://api.example/run"}, "Making request POST https://api.example/run", "Made request POST https://api.example/run"],
  [TOOL_NAME.HTTP_REQUEST, {url: "https://api.example/run"}, "Making request GET https://api.example/run", "Made request GET https://api.example/run"],
];

export const NOW = 10_000;
const RUNNING_FOR_MS = 2_000;

const DONE_MS = 700;
const { SUCCEEDED, FAILED } = TOOL_CALL_STATUS;

export const RECEIVED: FleetTurnStatus = "received";
export const PROCESSED: FleetTurnStatus = "processed";

export function call(over: Partial<FleetToolCall> & { name: string }): FleetToolCall {
  return { startedAtMs: NOW - RUNNING_FOR_MS, ms: DONE_MS, done: true, status: SUCCEEDED, ...over };
}

export function running(over: Partial<FleetToolCall> & { name: string }): FleetToolCall {
  return { startedAtMs: NOW - RUNNING_FOR_MS, ms: null, done: false, ...over };
}

export function savedAndLiveTurns() {
  // One turn's calls, as the runner saved them at settle.
  const saved: SavedToolCall[] = [
    { call_id: "f1:0", name: TOOL_NAME.FILE_READ, arguments: { path: "/workspace/a.md" }, status: SUCCEEDED, output_head: "# A", output_line_count: 1, duration_ms: DONE_MS },
    { call_id: "f1:1", name: TOOL_NAME.HTTP_REQUEST, arguments: { method: "POST", url: "https://x" }, status: FAILED, output_head: "denied", output_line_count: 1, duration_ms: DONE_MS },
    { call_id: "f1:2", name: TOOL_NAME.FILE_EDIT, arguments: { path: "d.yaml", edits: [{ old_text: "a\nb", new_text: "a\nc" }] }, status: SUCCEEDED, duration_ms: DONE_MS },
  ];
  const settled = { turn_id: "evt_reload", actor: "steer:user_abc", status: PROCESSED, response_text: "Done." };
  // Live: the same calls frame by frame through the reducer, then the turn settles.
  let live: FleetTurn[] = [{ ...rowToTurn(row({ ...settled, status: RECEIVED })), role: "user" }];
  for (const savedCall of saved) {
    const { call_id, name, arguments: args, duration_ms, ...outcome } = savedCall;
    const frames: LiveFrame[] = [
      { kind: FRAME_KIND.TOOL_CALL_STARTED, turn_id: settled.turn_id, name, call_id, args_redacted: args },
      { kind: FRAME_KIND.TOOL_CALL_COMPLETED, turn_id: settled.turn_id, name, call_id, ms: duration_ms, ...outcome },
    ];
    for (const frame of frames) live = applyLiveFrame(live, frame, NOW);
  }
  live = live.map((turn) => ({ ...turn, status: PROCESSED }));
  // Reloaded: the saved row the server reads, mapped the way the page maps it.
  const reloaded: FleetTurn = { ...rowToTurn(row({ ...settled, tool_calls: { calls: saved } })), role: "user" };
  return {live, reloaded};
}

export function renderThread() {
  const view = renderToolThread();
  for (const group of screen.queryAllByRole("button", {name: /^Tool activity:/})) fireEvent.click(group);
  for (const heading of document.querySelectorAll("[data-command-heading]")) {
    const button = heading.closest("button");
    if (button) fireEvent.click(button);
  }
  return view;
}

export function renderCalls(tools: FleetToolCall[], status: FleetTurnStatus = PROCESSED, extra: Parameters<typeof ev>[0] | object = {}) {
  mockStream([ev({ id: "evt_tools", role: "user", actor: "operator", text: "Go", status, tools, ...extra })]);
  return renderThread();
}
