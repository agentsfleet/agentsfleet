import { row as registryRow } from "./fleet-stream-registry-fixtures";
import { streamWrapper } from "./fleet-streams";
import { renderHook } from "@testing-library/react";
import { useFleetTurnStream } from "@/components/domain/conversation/stream/useFleetTurnStream";
import type { TurnDetail, TurnRow } from "@/lib/api/turns";

export const WS = "ws_1";
export const ZID = "zomb_1";

export function row(over: Partial<TurnDetail> = {}): TurnDetail {
  return registryRow({ fleet_id: ZID, ...over });
}

export function mount(initial: TurnRow[] = []) {
  return renderHook(() => useFleetTurnStream(WS, ZID, initial), {wrapper: streamWrapper});
}
