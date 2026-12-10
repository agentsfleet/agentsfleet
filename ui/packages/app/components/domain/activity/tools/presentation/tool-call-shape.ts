import type { FileChange } from "@/lib/streaming/fleet-stream-tool-trace";

// What a tool cell is made of, shared by every copy map: the tool names, the
// body kinds a cell can draw, and the copy a call's arguments become.

/** Tool names as `afr_tools::catalog` spells them. */
export const TOOL_NAME = {
  FILE_READ: "file_read",
  FILE_WRITE: "file_write",
  FILE_EDIT: "file_edit",
  HTTP_REQUEST: "http_request",
  MEMORY_STORE: "memory_store",
  MEMORY_RECALL: "memory_recall",
  MEMORY_LIST: "memory_list",
  MEMORY_FORGET: "memory_forget",
  RUN_COMMAND: "run_command",
  SHELL: "shell",
  MANAGE_PROCESS: "manage_process",
  APPLY_PATCH: "apply_patch",
  GIT: "git",
  PROPOSE_CHANGE: "propose_change",
  IMAGE: "image",
  BROWSER: "browser",
  BROWSER_OPEN: "browser_open",
  SCREENSHOT: "screenshot",
  WEB_FETCH: "web_fetch",
  WEB_SEARCH: "web_search",
  NOTIFY: "notify",
  UPDATE_PLAN: "update_plan",
  MESSAGE: "message",
  ASK_USER: "ask_user",
  REQUEST_ACCESS: "request_access",
  SCHEDULE: "schedule",
  CRON_ADD: "cron_add",
  CRON_LIST: "cron_list",
  CRON_REMOVE: "cron_remove",
  CRON_UPDATE: "cron_update",
  CRON_RUN: "cron_run",
  CRON_RUNS: "cron_runs",
  FLEET_ACTIVITY: "fleet_activity",
  FLEET_STEER: "fleet_steer",
  TRIGGER_ADD: "trigger_add",
  TRIGGER_LIST: "trigger_list",
  TRIGGER_REMOVE: "trigger_remove",
  TASK_START: "task_start",
  TASK_INPUT: "task_input",
  TASK_CONTROL: "task_control",
  SPAWN_AGENT: "spawn_agent",
  SEND_INPUT: "send_input",
  FOLLOWUP_TASK: "followup_task",
  WAIT_AGENT: "wait_agent",
  LIST_AGENTS: "list_agents",
  INTERRUPT_AGENT: "interrupt_agent",
  CLOSE_AGENT: "close_agent",
  LS: "ls",
  FIND: "find",
  GREP: "grep",
  CURRENT_TIME: "current_time",
  SLEEP: "sleep",
  TOOL_SEARCH: "tool_search",
  LIST_MCP_RESOURCES: "list_mcp_resources",
  LIST_MCP_RESOURCE_TEMPLATES: "list_mcp_resource_templates",
  READ_MCP_RESOURCE: "read_mcp_resource",
  DELEGATE: "delegate",
  SPAWN: "spawn",
} as const;

export const TOOL_BODY = {
  OUTPUT: "output",
  CHANGES: "changes",
  PLAN: "plan",
} as const;

export type ToolBodyKind = (typeof TOOL_BODY)[keyof typeof TOOL_BODY];

/** `afr_tools::plan` step statuses. */
export const PLAN_STATUS = {
  PENDING: "pending",
  IN_PROGRESS: "in_progress",
  COMPLETED: "completed",
} as const;

export type PlanStatus = (typeof PLAN_STATUS)[keyof typeof PLAN_STATUS];

export type PlanStep = { step: string; status: PlanStatus };

/** What sits under a cell's header, besides its arguments. Every edit is one
 * kind: the files it changed and the lines each gained and lost, as the
 * runner recorded them. */
export type ToolBody =
  | { kind: typeof TOOL_BODY.OUTPUT }
  | { kind: typeof TOOL_BODY.CHANGES; changes: readonly FileChange[] }
  | { kind: typeof TOOL_BODY.PLAN; explanation: string | null; steps: readonly PlanStep[] };

export type Verbs = { readonly running: string; readonly done: string };

export type ToolCopy = {
  verbs: Verbs;
  target: string;
  body: ToolBody;
};

/** What a known tool's cell names when the runner kept none of its arguments:
 * it drops them whole past its own budget, and nothing is invented instead. */
export const ARGS_NOT_RECORDED = "(arguments not recorded)";

export function plainCopy(verbs: Verbs, target: string): ToolCopy {
  return { verbs, target, body: { kind: TOOL_BODY.OUTPUT } };
}
