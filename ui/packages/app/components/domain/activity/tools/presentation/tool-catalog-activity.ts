import { TOOL_NAME } from "./tool-call-shape";

export type ActivityKind = "read" | "write" | "list" | "command" | "request" | "pull-request" | "check" | "tool" | "access" | "approved-access" | "message" | "schedule" | "task" | "agent" | "image";

/** Named operations whose arguments do not need to be opened to identify them. */
export const CATALOG_ACTIVITY: ReadonlyMap<string, readonly [running: string, done: string, kind: ActivityKind]> = new Map([
  [TOOL_NAME.ASK_USER, ["Asking a question", "Asked a question", "message"]],
  [TOOL_NAME.REQUEST_ACCESS, ["Requesting access", "Requested access", "access"]],
  [TOOL_NAME.TRIGGER_ADD, ["Adding trigger", "Added trigger", "schedule"]],
  [TOOL_NAME.TRIGGER_LIST, ["Listing triggers", "Listed triggers", "schedule"]],
  [TOOL_NAME.TRIGGER_REMOVE, ["Removing trigger", "Removed trigger", "schedule"]],
  [TOOL_NAME.TASK_START, ["Starting background task", "Started background task", "task"]],
  [TOOL_NAME.TASK_INPUT, ["Steering background task", "Steered background task", "task"]],
  [TOOL_NAME.TASK_CONTROL, ["Requesting task control", "Requested task control", "task"]],
  [TOOL_NAME.SPAWN_AGENT, ["Starting helper", "Started helper", "agent"]],
  [TOOL_NAME.SEND_INPUT, ["Sending helper input", "Sent helper input", "agent"]],
  [TOOL_NAME.FOLLOWUP_TASK, ["Starting helper follow-up", "Started helper follow-up", "agent"]],
  [TOOL_NAME.WAIT_AGENT, ["Waiting for helper result", "Read helper result", "agent"]],
  [TOOL_NAME.LIST_AGENTS, ["Listing helpers", "Listed helpers", "agent"]],
  [TOOL_NAME.INTERRUPT_AGENT, ["Interrupting helper", "Interrupted helper", "agent"]],
  [TOOL_NAME.CLOSE_AGENT, ["Closing helper", "Closed helper", "agent"]],
  [TOOL_NAME.LS, ["Listing directory", "Listed directory", "list"]],
  [TOOL_NAME.FIND, ["Finding files", "Found files", "list"]],
  [TOOL_NAME.GREP, ["Searching files", "Searched files", "list"]],
  [TOOL_NAME.CURRENT_TIME, ["Reading current time", "Read current time", "schedule"]],
  [TOOL_NAME.SLEEP, ["Waiting", "Waited", "schedule"]],
  [TOOL_NAME.TOOL_SEARCH, ["Finding tool", "Found tool", "tool"]],
  [TOOL_NAME.LIST_MCP_RESOURCES, ["Listing resources", "Listed resources", "list"]],
  [TOOL_NAME.LIST_MCP_RESOURCE_TEMPLATES, ["Listing resource templates", "Listed resource templates", "list"]],
  [TOOL_NAME.READ_MCP_RESOURCE, ["Reading resource", "Read resource", "read"]],
  [TOOL_NAME.MESSAGE, ["Posting progress", "Posted progress", "message"]],
  [TOOL_NAME.NOTIFY, ["Sending notification", "Sent notification", "message"]],
  [TOOL_NAME.IMAGE, ["Viewing image", "Viewed image", "image"]],
  [TOOL_NAME.SCREENSHOT, ["Capturing page", "Captured page", "image"]],
  [TOOL_NAME.BROWSER_OPEN, ["Opening page", "Opened page", "read"]],
]);
