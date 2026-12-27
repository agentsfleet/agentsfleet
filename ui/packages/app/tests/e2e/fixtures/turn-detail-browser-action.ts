import type { TurnDetail } from "@/lib/api/turns";
import type { MemoryAccess } from "@/lib/types";
import { MemoryAccessSchema, MemoryPageSchema } from "@/lib/api/memory-schemas";
import { fleetPath } from "@/lib/api/fleet-paths";

const READ_TIMEOUT_MS = 5_000;

// A component fixture cannot execute a Next Server Action. The browser test
// supplies its HTTP boundary; production continues to use the server-held token.
export async function getFleetTurnAction(workspace: string, fleet: string, turn: string) {
  const response = await fetch(`/turn-details?${new URLSearchParams({workspace, fleet, turn})}`, {signal: AbortSignal.timeout(READ_TIMEOUT_MS)});
  if (!response.ok) return {ok: false as const, error: "Record unavailable"};
  const data: TurnDetail = await response.json();
  return {ok: true as const, data};
}

// Lifecycle writes are deliberately unavailable in this visual fixture.
export async function setFleetStatusAction() {return {ok: false, error: "Visual fixture does not change fleet state"};}
export async function deleteFleetAction() {return {ok: false, error: "Visual fixture does not delete fleets"};}
export async function listFleetMemoriesAction(workspace: string, fleet: string, cursor: string | null = null) {
  const query = cursor ? `?${new URLSearchParams({starting_after: cursor})}` : "";
  const response = await fetch(`/live${fleetPath(workspace, fleet)}/memories${query}`, {signal: AbortSignal.timeout(READ_TIMEOUT_MS)});
  if (!response.ok) return {ok: false as const, error: "Saved memories unavailable"};
  const data = MemoryPageSchema.parse(await response.json());
  return {ok: true as const, data};
}
export async function setMemoryAccessAction(workspace: string, fleet: string, change: Partial<MemoryAccess>) {
  const response = await fetch(`/live${fleetPath(workspace, fleet)}/memory-access`, {
    method: "PATCH", body: JSON.stringify(change), headers: {"Content-Type": "application/json"}, signal: AbortSignal.timeout(READ_TIMEOUT_MS),
  });
  if (!response.ok) return {ok: false as const, error: "Memory sharing unavailable"};
  const data = MemoryAccessSchema.parse(await response.json());
  return {ok: true as const, data};
}
export async function forgetMemoryAction() {return {ok: false, error: "Visual fixture does not remove memories"};}
