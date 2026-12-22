import type { ReactNode } from "react";
import type { MessageState } from "@assistant-ui/react";
import { createContext, memo } from "react";
import { ToolCallList } from "./FleetToolCalls";
import { toolGroupActivity, type ToolOverrides } from "./presentation/tool-call-activity";
import { readRunProgress } from "./presentation/run-progress";
import { FleetLiveUpdates } from "../../conversation/chrome/FleetLiveUpdates";

type Props = {
  content: MessageState["content"];
  indices: readonly number[];
  running: boolean;
  step?: string;
  paused?: boolean;
  wallMs?: number | null;
  turnId: string;
  failedCommandId?: string;
  overrides?: ToolOverrides;
  children: ReactNode;
};

export const ToolStates = createContext<ToolOverrides | undefined>(undefined);

export const FleetToolGroup = memo(function FleetToolGroup(props: Props) {
  const {content, indices, running, children} = props;
  const activity = toolGroupActivity(content, indices, running, groupDuration(props), props.failedCommandId, props.overrides);
  const states = new Map(props.overrides);
  for (const id of activity.recoveredCalls ?? []) states.set(id, "recovered");
  return <ToolCallList paused={props.paused} step={props.step} activity={activity}>
    <ToolStates.Provider value={states}>
      <FleetLiveUpdates paused={props.paused ?? false}>{children}</FleetLiveUpdates>
    </ToolStates.Provider>
  </ToolCallList>;
}, sameToolGroup);

// Conversion reallocates part wrappers but retains a call's cached fields.
// Compare those fields so text outside this group cannot replace open rows.
function sameToolGroup(previous: Props, next: Props): boolean {
  return previous.paused === next.paused && previous.step === next.step && previous.turnId === next.turnId &&
    previous.failedCommandId === next.failedCommandId && previous.running === next.running && groupDuration(previous) === groupDuration(next) && previous.indices.length === next.indices.length &&
    previous.indices.every((index, position) => {
      const before = previous.content[index], after = next.content[index];
      return index === next.indices[position] && before?.type === "tool-call" && after?.type === "tool-call" &&
        previous.overrides?.get(before.toolCallId) === next.overrides?.get(after.toolCallId) &&
        before.toolCallId === after.toolCallId && before.toolName === after.toolName && before.args === after.args &&
        before.argsText === after.argsText && before.result === after.result && before.isError === after.isError && before.timing === after.timing;
    });
}

/** Only the group containing every call can show the duration of the run. */
function groupDuration({content, indices, running, wallMs}: Props) {
  return !running && readRunProgress(content).toolCount === indices.length ? wallMs : null;
}
