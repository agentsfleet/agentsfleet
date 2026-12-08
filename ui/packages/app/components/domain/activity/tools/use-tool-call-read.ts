import { useEffect, useState } from "react";
import type { FleetScope } from "../../conversation/stream/FleetScope";
import { readToolCall, type ToolCallRead } from "@/lib/streaming/fleet-tool-call-reader";

export function useToolCallRead({ workspaceId, fleetId }: FleetScope, turnId: string, callId: string): ToolCallRead | null {
  const key = JSON.stringify([workspaceId, fleetId, turnId, callId]);
  const [read, setRead] = useState<{key: string; result: ToolCallRead} | null>(null);
  useEffect(() => {
    const inflight = new AbortController();
    void readToolCall({ workspaceId, fleetId, turnId, callId }, inflight.signal).then((result) => {
      if (!inflight.signal.aborted) setRead({key, result});
    });
    return () => inflight.abort();
  }, [key, workspaceId, fleetId, turnId, callId]);
  return read?.key === key ? read.result : null;
}
