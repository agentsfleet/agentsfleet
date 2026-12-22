import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { TOOL_NAME } from "./tool-call-shape";
import { pathArg, scalarArg, stringArg } from "./tool-call-text";

type Call = {toolName: string; args: ToolArgs};

const COMMAND = "command";
const READ_METHOD = "GET";
// Looking for a file changes nothing, so finding none costs the run nothing once a later step works.
const LOOKUPS: ReadonlySet<string> = new Set([TOOL_NAME.FILE_READ, TOOL_NAME.LS, TOOL_NAME.FIND, TOOL_NAME.GREP]);

export function isCommand(name: string): boolean {
  return name === TOOL_NAME.RUN_COMMAND || name === TOOL_NAME.SHELL;
}

/** Whether a later step that worked makes this failed one good: it did the same job, or the failure was only a look. */
export function makesGood(failed: Call, later: Call): boolean {
  return LOOKUPS.has(failed.toolName) || job(failed) === job(later);
}

/** What a call set out to do. A tool that does several jobs names which one, so a success at another cannot hide a failure. */
function job({toolName, args}: Call): string {
  if (isCommand(toolName)) return COMMAND;
  switch (toolName) {
    case TOOL_NAME.FILE_WRITE: case TOOL_NAME.FILE_EDIT: return `write ${pathArg(args)}`;
    case TOOL_NAME.HTTP_REQUEST: {
      const method = stringArg(args, "method") ?? READ_METHOD;
      return method === READ_METHOD ? method : `${method} ${stringArg(args, "url") ?? ""}`;
    }
    case TOOL_NAME.MANAGE_PROCESS: return `${toolName} ${scalarArg(args, "process_id") ?? scalarArg(args, "session_id") ?? ""}`;
    case TOOL_NAME.GIT: return `${toolName} ${Array.isArray(args.args) ? String(args.args[0]) : ""}`;
    case TOOL_NAME.TRIGGER_ADD: return `${toolName} ${stringArg(args, "kind") ?? ""}`;
    case TOOL_NAME.REQUEST_ACCESS: return `${toolName} ${stringArg(args, "name") ?? ""}`;
    case TOOL_NAME.SCHEDULE: case TOOL_NAME.BROWSER: return `${toolName} ${stringArg(args, "action") ?? ""}`;
    default: return toolName;
  }
}
