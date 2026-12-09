"use client";

import type { FleetProcessCard, FleetSubagentCard } from "@/lib/streaming/fleet-stream-lifecycle";

type Props = {
  subagents?: readonly FleetSubagentCard[];
  processes?: readonly FleetProcessCard[];
};

/** Concise operator cards for active/settled subagents and background processes. */
export function FleetLifecycleCards({ subagents = [], processes = [] }: Props) {
  if (subagents.length === 0 && processes.length === 0) return null;
  return (
    <div className="space-y-xs py-xs text-label text-muted-foreground" data-testid="fleet-lifecycle-cards">
      {subagents.length > 0 ? (
        <ul className="space-y-2xs" aria-label="Subagents">
          {subagents.map((item) => (
            <li
              key={item.childLaneId}
              data-subagent-id={item.childLaneId}
              className="flex flex-wrap items-center gap-xs"
            >
              <span className="font-medium text-foreground">{item.role}</span>
              <span>{item.workspaceMode}</span>
              <span>· {item.status}</span>
            </li>
          ))}
        </ul>
      ) : null}
      {processes.length > 0 ? (
        <ul className="space-y-2xs" aria-label="Background processes">
          {processes.map((proc) => (
            <li
              key={proc.processId}
              data-process-id={proc.processId}
              className="flex flex-wrap items-center gap-xs"
            >
              <span className="font-medium text-foreground">
                {proc.command ?? `Process ${proc.processId}`}
              </span>
              {proc.daemon ? <span>daemon</span> : null}
              <span>· {proc.status}</span>
              {proc.exitCode !== undefined ? <span>(exit {proc.exitCode})</span> : null}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
