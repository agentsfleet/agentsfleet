import { OverflowLabel } from "@/components/shared/OverflowLabel";
import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { cn } from "@agentsfleet/design-system";
import { CELL_STATE, type CellState } from "./copy/tool-call-copy";
import { toolActivity, toolActivityLabel } from "./presentation/tool-call-activity";
import { TOOL_NAME } from "./presentation/tool-call-shape";
import { ACTIVITY_ICONS, CELL_COPY } from "./presentation/tool-call-presentation";

export function ToolCallHeader({name, args, state, expanded, sessionOpen}: {
  name: string; args: ToolArgs | undefined; state: CellState; expanded: boolean; sessionOpen: boolean;
}) {
  const status = CELL_COPY[state];
  const activity = toolActivity(name, args, state);
  const command = activity.kind === "command";
  const Icon = ACTIVITY_ICONS[activity.kind];
  return <span data-command-heading="" className="inline-flex min-w-0 flex-1 items-center gap-md text-left">
    <Icon aria-hidden="true" data-tool-bullet="" className={cn("size-4 shrink-0", state === CELL_STATE.RUNNING || state === CELL_STATE.SUCCEEDED ? "text-muted-foreground" : status.tone)} />
    <span className={cn("min-w-0 flex-1", command && "sm:flex sm:items-baseline sm:gap-sm")} data-chat-loading={state === CELL_STATE.RUNNING}>
      <span className="shrink-0">{sessionOpen ? "Started command" : toolActivityLabel(activity, true)}</span>
      {activity.target && command && !expanded ?
        <>{" "}<OverflowLabel className="flex-1 font-mono" title={activity.target}><code>{activity.target}</code></OverflowLabel></> :
        (name === TOOL_NAME.WEB_SEARCH || name === TOOL_NAME.WEB_FETCH) && activity.target ?
          <span className="block wrap-anywhere sm:ml-sm sm:inline">{activity.target}</span> : null}
    </span>
    <span className="sr-only">{sessionOpen ? " Process was still running" : ` ${status.label}`}</span>
  </span>;
}
