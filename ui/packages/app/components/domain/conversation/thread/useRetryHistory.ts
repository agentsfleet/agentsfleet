import { createContext, useCallback, useEffect, useMemo, useState } from "react";
import { AGENTSFLEET_TURN_STATUS as TURN, type FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { isSteerBy } from "@/lib/turns/turn-summary";

type Link = [original: string, retry: string];
type Resolution = "succeeded" | "retried";
const NO_RETRIES: ReadonlyMap<string, Resolution> = new Map();
export const RetryHistory = createContext(NO_RETRIES);

// Only the send acknowledgement identifies a retry. Repeated text may be a new request.
export function retryOutcomes(turns: readonly FleetTurn[], links: readonly Link[], subject: string | null) {
  if (!links.length) return NO_RETRIES;
  const outcomes = new Map<string, Resolution>();
  const byId = new Map(turns.map(turn => [turn.id, turn]));
  // Walk backwards so a successful third attempt also retires the first failure.
  for (const [id, next] of [...links].reverse()) {
    const original = byId.get(id);
    const retry = byId.get(next);
    if (id === next || !original || !retry || original.status !== TURN.AGENT_ERROR || retry.replyRecovering ||
        !isSteerBy(original.actor, subject) || !isSteerBy(retry.sentAs ?? retry.actor, subject)) continue;
    if (retry.status === TURN.PROCESSED || outcomes.get(next) === "succeeded") outcomes.set(id, "succeeded");
    else if (retry.status === TURN.AGENT_ERROR && !outcomes.has(id)) outcomes.set(id, "retried");
  }
  return outcomes;
}

// The server does not return retry ancestry. Keep only IDs, scoped to this tab and signed-in fleet.
function readLinks(key: string): Link[] {
  try {
    const links: unknown = JSON.parse(sessionStorage.getItem(key) ?? "[]");
    return Array.isArray(links) ? links.filter((pair): pair is Link =>
      Array.isArray(pair) && pair.length === 2 && pair.every(id => typeof id === "string")) : [];
  } catch {return [];}
}

export function useRetryHistory(workspace: string, fleet: string, subject: string | null, turns: readonly FleetTurn[]) {
  const key = JSON.stringify(["fleet-retries", workspace, fleet, subject]);
  const [links, setLinks] = useState<Link[]>([]);
  useEffect(() => {setLinks(readLinks(key));}, [key]);
  const accepted = useCallback((original: string, retry: string) => {
    setLinks(previous => [...previous, [original, retry] as Link]);
  }, []);
  useEffect(() => {
    if (!links.length) return;
    try {sessionStorage.setItem(key, JSON.stringify(links));} catch { /* In-memory links still work. */ }
  }, [key, links]);
  const outcomes = useMemo(() => retryOutcomes(turns, links, subject), [turns, links, subject]);
  return {accepted, outcomes};
}
