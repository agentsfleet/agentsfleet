import type { StyleOpts } from "../../output/palette.ts";
import { isRecord, isString } from "../../lib/guards.ts";
import { ColorMode } from "../../output/capability.ts";
import { palette } from "../../output/palette.ts";
import { activityText } from "./task-activity.ts";
import { fileActivity } from "./file-activity.ts";
import { toolInput, toolReceipt } from "./tool-receipts.ts";

// The daemon's tool-call frame kinds, named once for every reader of them.
export const KIND_TOOL_CALL_STARTED = "tool_call_started" as const;
export const KIND_TOOL_CALL_PROGRESS = "tool_call_progress" as const;
export const KIND_TOOL_CALL_COMPLETED = "tool_call_completed" as const;
export const TOOL_CALL_KINDS: ReadonlySet<string> = new Set([KIND_TOOL_CALL_STARTED, KIND_TOOL_CALL_PROGRESS, KIND_TOOL_CALL_COMPLETED]);
const OUTCOME_STYLE = new Map([["succeeded", palette.success], ["failed", palette.error], ["interrupted", palette.warn]]);
const RUNNING = "running";
const STARTING = "starting";
const UNKNOWN = "outcome unavailable";
const SUCCEEDED = "succeeded";

/** One owned turn's command observations and bounded saved-result readback. */
export class ToolActivityPrinter {
  readonly #print: (line: string) => void;
  readonly #style: StyleOpts;
  readonly #seen = new Map<string, string>();
  readonly #completed = new Set<string>();
  readonly #args = new Map<string, Record<string, unknown>>();

  constructor(print: (line: string) => void, style: StyleOpts = {mode: ColorMode.NONE}) {
    this.#print = print;
    this.#style = style;
  }

  reset(): void {
    this.#seen.clear();
    this.#completed.clear();
    this.#args.clear();
  }

  frame(kind: string, payload: Record<string, unknown>): boolean {
    if (!TOOL_CALL_KINDS.has(kind)) return false;
    const name = payload["name"];
    if (!isString(name)) return true;
    const finished = kind === KIND_TOOL_CALL_COMPLETED;
    const call = payload["call_id"];
    if (isString(call) && this.#completed.has(call)) return true;
    const recorded = payload["status"];
    const status = kind === KIND_TOOL_CALL_STARTED ? STARTING : !finished ? RUNNING
      : isString(recorded) && OUTCOME_STYLE.has(recorded) ? recorded : UNKNOWN;
    const duration = payload["ms"] ?? payload["elapsed_ms"];
    const paint = finished ? OUTCOME_STYLE.get(status) ?? palette.muted : palette.pulse;
    const ms = typeof duration === "number" && Number.isFinite(duration) && duration >= 0 ? ` ${duration}ms` : "";
    const input = payload["args_redacted"];
    const args = isRecord(input) ? input : isString(call) ? this.#args.get(call) : undefined;
    const showInput = isRecord(input) && kind !== KIND_TOOL_CALL_PROGRESS;
    const lines = [
      `[tool] ${activityText(name)} ${paint(status, this.#style)}${ms}`,
      ...toolDetails(name, payload, status, args, showInput, this.#style),
    ];
    const text = lines.join("\n");
    if (isString(call)) {
      if (finished) {
        this.#completed.add(call);
        this.#args.delete(call);
      } else if (kind === KIND_TOOL_CALL_STARTED && args !== undefined) this.#args.set(call, args);
      const key = `${kind}:${call}`;
      if (this.#seen.get(key) === text) return true;
      this.#seen.set(key, text);
      if (this.#seen.size > 600) {
        const oldest = this.#seen.keys().next().value;
        if (oldest !== undefined) this.#seen.delete(oldest);
      }
    }
    this.#print(text);
    return true;
  }

  history(value: unknown): void {
    if (!isRecord(value) || !Array.isArray(value["calls"])) return;
    // The saved trace lists every call the run made; no count caps it.
    for (const call of value["calls"]) {
      if (!isRecord(call)) continue;
      const id = call["call_id"];
      // Live completion frames carry the same outcome without the saved arguments.
      if (isString(id) && this.#completed.has(id)) continue;
      this.frame(KIND_TOOL_CALL_COMPLETED, {...call, args_redacted: call["arguments"], ms: call["duration_ms"]});
    }
  }
}

function toolDetails(name: string, payload: Record<string, unknown>, status: string,
  args: Record<string, unknown> | undefined, showInput: boolean, style: StyleOpts): string[] {
  const head = payload["output_head"];
  const tail = payload["output_tail"];
  const details = status === SUCCEEDED ? toolReceipt(name, args, head ?? tail, style) : undefined;
  if (details !== undefined) return details;
  const edited = fileActivity(name, payload["changes"], status);
  const lines = edited !== undefined ? [edited] : showInput ? toolInput(name, args) : [];
  if (isString(head) && head) lines.push(activityText(head));
  if (isString(tail) && tail && tail !== head) lines.push("…", activityText(tail));
  const code = payload["exit_code"];
  if (typeof code === "number" && Number.isSafeInteger(code)) lines.push(`Exit ${code}`);
  return lines;
}
