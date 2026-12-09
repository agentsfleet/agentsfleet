import { isString } from "../../lib/guards.ts";
import { activityText } from "./task-activity.ts";

export const KIND_SUBAGENT_SPAWNED = "subagent_spawned" as const;
export const KIND_SUBAGENT_MESSAGED = "subagent_messaged" as const;
export const KIND_SUBAGENT_SETTLED = "subagent_settled" as const;
export const KIND_PROCESS_STARTED = "process_started" as const;
export const KIND_PROCESS_EXITED = "process_exited" as const;

export const LIFECYCLE_KINDS: ReadonlySet<string> = new Set([
  KIND_SUBAGENT_SPAWNED,
  KIND_SUBAGENT_MESSAGED,
  KIND_SUBAGENT_SETTLED,
  KIND_PROCESS_STARTED,
  KIND_PROCESS_EXITED,
]);

export interface SubagentSummaryRow {
  readonly conversation_id?: string | null;
  readonly role?: string | null;
  readonly workspace_mode?: string | null;
  readonly status?: string | null;
}

const field = (payload: Record<string, unknown>, key: string, fallback: string): string => {
  const value = payload[key];
  return isString(value) && value.length > 0 ? activityText(value) : fallback;
};

const formatLifecycleLine = (kind: string, payload: Record<string, unknown>): string => {
  const status = field(payload, "status", "unknown");
  if (kind === KIND_PROCESS_STARTED) {
    const id = field(payload, "process_id", "unknown");
    const cmd = field(payload, "command", "");
    return `[process] started ${id}${cmd ? ` (${cmd})` : ""} · ${status}`;
  }
  if (kind === KIND_PROCESS_EXITED) {
    const id = field(payload, "process_id", "unknown");
    const code = payload["exit_code"];
    const exit = typeof code === "number" && Number.isSafeInteger(code) ? ` (exit ${code})` : "";
    return `[process] exited ${id} · ${status}${exit}`;
  }
  const role = field(payload, "role", "subagent");
  const mode = field(payload, "workspace_mode", "inherit");
  if (kind === KIND_SUBAGENT_SPAWNED) return `[subagent] spawned ${role} (${mode}) · ${status}`;
  if (kind === KIND_SUBAGENT_MESSAGED) {
    const dir = field(payload, "direction", "");
    return `[subagent] messaged ${role}${dir ? ` (${dir})` : ""} · ${status}`;
  }
  return `[subagent] settled ${role} (${mode}) · ${status}`;
};

export const formatSubagentSummary = (row: SubagentSummaryRow): string => {
  const role = isString(row.role) && row.role.length > 0 ? activityText(row.role) : "subagent";
  const mode = isString(row.workspace_mode) && row.workspace_mode.length > 0
    ? activityText(row.workspace_mode)
    : "inherit";
  const status = isString(row.status) && row.status.length > 0 ? activityText(row.status) : "unknown";
  return `  ${role} (${mode}) · ${status}`;
};

/** Renders subagent and background process frames in TTY mode while retaining verbatim JSON frames. */
export class LifecycleActivityPrinter {
  readonly #print: (line: string) => void;
  readonly #seen = new Set<string>();
  readonly #events: Record<string, unknown>[] = [];

  constructor(print: (line: string) => void) {
    this.#print = print;
  }

  reset(): void {
    this.#seen.clear();
    this.#events.length = 0;
  }

  events(): ReadonlyArray<Record<string, unknown>> {
    return this.#events;
  }

  frame(kind: string, payload: Record<string, unknown>): boolean {
    if (!LIFECYCLE_KINDS.has(kind)) return false;
    const id = field(payload, "child_lane_id", field(payload, "process_id", ""));
    const status = field(payload, "status", "");
    const dir = field(payload, "direction", "");
    const key = `${kind}:${id}:${status}:${dir}`;
    if (this.#seen.has(key)) return true;
    this.#seen.add(key);
    this.#events.push({ kind, ...payload });
    this.#print(formatLifecycleLine(kind, payload));
    return true;
  }
}
