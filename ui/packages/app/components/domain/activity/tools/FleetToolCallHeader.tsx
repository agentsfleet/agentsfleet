import { OverflowLabel } from "@/components/shared/OverflowLabel";
import type { ToolActivity } from "./presentation/tool-call-activity";
import { cn } from "@agentsfleet/design-system";
import { CELL_STATE, type CellState } from "./copy/tool-call-copy";
import { toolActivityLabel } from "./presentation/tool-call-activity";
import { ARGS_NOT_RECORDED, TOOL_NAME } from "./presentation/tool-call-shape";
import { CELL_COPY, receiptIcon } from "./presentation/tool-call-presentation";
import { useFleetLiveUpdates } from "../../conversation/chrome/FleetLiveUpdates";

export function ToolCallHeader({name, activity, state, expanded}: {
  name: string; activity: ToolActivity; state: CellState; expanded: boolean;
}) {
  const status = CELL_COPY[state];
  const recovered = state === CELL_STATE.RECOVERED;
  const liveUpdates = useFleetLiveUpdates(false, state === CELL_STATE.RUNNING);
  const held = liveUpdates !== "live";
  const running = state === CELL_STATE.RUNNING && !held;
  const command = name === TOOL_NAME.RUN_COMMAND || name === TOOL_NAME.SHELL;
  const technical = command || name === TOOL_NAME.FILE_READ || name === TOOL_NAME.FILE_WRITE || name === TOOL_NAME.FILE_EDIT ||
    name === TOOL_NAME.HTTP_REQUEST || name === TOOL_NAME.GIT || name === TOOL_NAME.LS || name === TOOL_NAME.FIND || name === TOOL_NAME.GREP;
  const target = activity.target;
  const showTarget = !!target && target !== ARGS_NOT_RECORDED && activity.kind !== "tool" && !(command && expanded);
  const {Icon, weight} = receiptIcon(name, activity.kind);
  return <span data-command-heading="" className="inline-flex min-w-0 flex-1 items-center gap-md text-left">
    <Icon aria-hidden="true" weight={weight} data-tool-bullet="" className={cn("size-4 shrink-0", state === CELL_STATE.SUCCEEDED ? "text-inherit" : status.tone, (held || activity.kind === "approved-access") && "text-muted-foreground")} />
    <span className={cn("min-w-0 flex-1", showTarget && "summary:flex summary:items-center summary:gap-sm", running && "text-foreground")} data-chat-loading={running}>
      <span className={cn("shrink-0 font-semibold", recovered && "text-muted-foreground", (state === CELL_STATE.FAILED || state === CELL_STATE.INTERRUPTED || state === CELL_STATE.ATTENTION) && status.tone)}>{toolActivityLabel(activity, true)}</span>
      {showTarget ? <>{" "}{name === TOOL_NAME.ASK_USER || name === TOOL_NAME.WEB_SEARCH || name === TOOL_NAME.WEB_FETCH
        ? <span className="block wrap-anywhere summary:inline">{target}</span>
        : <OverflowLabel className={cn("flex-1", technical && "font-mono text-mono")} title={target}>{technical ? <code>{target}</code> : target}</OverflowLabel>}</> : null}
    </span>
    {activity.note && (!recovered || expanded) && <span className="max-w-[45%] text-end text-label text-attention">{" "}{activity.note}</span>}
    <span className="sr-only">{held ? " Last confirmed activity" : activity.sessionOpen ? " Process was still running" : (!recovered || expanded) && activity.note === status.label ? null : ` ${status.label}`}</span>
  </span>;
}
