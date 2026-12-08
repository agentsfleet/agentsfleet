"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { TurnRow } from "@/lib/api/turns";
import { fleetTurnDetailUrl } from "@/lib/api/turns-types";
import { readTurnDetail, stopTurn, TURN_STOP_KIND } from "@/lib/api/turn-stop";
import { readTurnDetailRoute } from "@/lib/streaming/fleet-stream-detail-reader";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { stoppableTurn } from "./stoppable-turn";

export type TurnStop = {
  /** Whether a turn of this fleet runs, so Stop shows. */
  visible: boolean;
  /** A Stop for the current turn is in flight. */
  stopping: boolean;
  notice?: string;
  stop: () => void;
};

/**
 * The composer's Stop over the fleet's live turns. The answer is applied to
 * the thread as the saved row it is, so the turn reads "Stopped" even when no
 * frame announces the PATCH. A 409 means the answer landed first: the saved
 * row is read again and shown, with no alarm, because the answer stands.
 */
export function useTurnStop(
  workspaceId: string,
  fleetId: string,
  turns: readonly FleetTurn[],
  reconcileRows: (rows: TurnRow[]) => void,
): TurnStop {
  const turnId = useMemo(() => stoppableTurn(turns), [turns]);
  const [operation, setOperation] = useState<{turnId: string; state: "stopping" | "unconfirmed" | "unread"} | null>(null);
  const current = operation?.turnId === turnId ? operation : null;
  const stopping = current?.state === "stopping";
  const owner = useRef<AbortController | null>(null);
  useEffect(() => () => {owner.current?.abort(); owner.current = null;}, []);
  const stop = useCallback(() => {
    if (turnId === null || stopping) return;
    owner.current?.abort();
    const controller = new AbortController();
    owner.current = controller;
    setOperation({turnId, state: "stopping"});
    void (async () => {
      const result = await stopTurn(fleetTurnDetailUrl(workspaceId, fleetId, turnId), controller.signal, readTurnDetail);
      if (controller.signal.aborted) return;
      if (result.kind === TURN_STOP_KIND.FAILED) {
        setOperation({turnId, state: "unconfirmed"});
        return;
      }
      if (result.kind === TURN_STOP_KIND.STOPPED) reconcileRows([result.answer]);
      if (result.kind === TURN_STOP_KIND.FINISHED) {
        const saved = await readTurnDetailRoute(workspaceId, fleetId, turnId, controller.signal);
        if (owner.current !== controller) return;
        if (!saved.ok) {
          setOperation({turnId, state: "unread"});
          return;
        }
        reconcileRows([saved.data]);
      }
      setOperation(null);
    })();
  }, [workspaceId, fleetId, turnId, stopping, reconcileRows]);
  const visible = turnId !== null;
  const notice = current?.state === "unconfirmed" ? "Couldn’t confirm that the turn stopped. Try Stop again."
    : current?.state === "unread" ? "The turn already finished. Its latest result couldn’t be loaded." : undefined;
  // One object per change, so the memoised viewport does not redraw on every frame.
  return useMemo(() => ({ visible, stopping, stop, notice }), [visible, stopping, stop, notice]);
}
