import type { TurnRow } from "@/lib/api/turns";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { ACTOR, THREAD_STATUS, TURN_STATUS } from "./turn-summary";

// The figures the chat's metrics strip shows, and the builders every side
// derives them with: the server's first render (from the thread page it
// already fetched), the stream registry (from the rows and frames it holds),
// and the live-tail frames the daemon publishes. Pure and dependency-light on
// purpose — it is imported by a Server Component, the streaming registry, and
// a client leaf alike.

// The fields the strip reads off one run, named once: the type, the pick off
// a row, and the field-wise comparison are all driven from this list, so a
// field added here reaches every one of them or none.
const RUN_FIGURE_KEYS = [
  "status",
  "failure_label",
  "failure_detail",
  "created_at",
  "tokens",
  "wall_ms",
  "cost_nanos",
] as const;

/** What the strip reads off one run: the list row's outcome and figures. */
export type RunFigures = Pick<TurnRow, (typeof RUN_FIGURE_KEYS)[number]>;

export type FleetRunSummary = {
  /** The fleet's lifecycle status as the server last reported it. */
  status: string;
  /** The newest run's figures, or null when the fleet has none yet. */
  latest: RunFigures | null;
  /** False when the read that would have carried `latest` failed. */
  latestAvailable: boolean;
  /** How many approvals wait on this fleet, as the server last counted. */
  pendingApprovals: number;
};

/**
 * What the live tail has said about the fleet itself, apart from its rows.
 * Null until a server render or a frame says; the strip falls back to the
 * server's figures for whichever fact is still null.
 */
export type FleetFacts = {
  status: string | null;
  pendingApprovals: number | null;
};

export const NO_FACTS: FleetFacts = Object.freeze({
  status: null,
  pendingApprovals: null,
}) as FleetFacts;

/** Any page of rows, newest first. The thread page qualifies: its rows carry
 * bodies the strip ignores. */
type RowsPage = { items: readonly TurnRow[] } | null;

/**
 * A null page means the read failed, which the strip reports as unavailable;
 * an empty page means the fleet has nothing yet, which it reports as empty.
 * The two must never collapse into one another.
 */
export function buildRunSummary(
  status: string,
  rows: RowsPage,
  pendingApprovals: number,
): FleetRunSummary {
  // The newest stored row: a waiting message leads a thread's first page, and
  // it is not the fleet's latest run.
  const newest = rows?.items.find((row) => row.actor !== ACTOR.CONFIG_RELOAD && SERVER_STATUSES.has(row.status));
  const waiting = newest?.status === TURN_STATUS.FLEET_ERROR && rows?.items[0]?.status === THREAD_STATUS.QUEUED;
  return {
    status,
    latest: waiting || newest === undefined ? null : figuresOfRow(newest),
    latestAvailable: rows !== null,
    pendingApprovals,
  };
}

/** The strip's view of a list row — only the fields it renders. */
export function figuresOfRow(row: TurnRow): RunFigures {
  const figures = Object.fromEntries(RUN_FIGURE_KEYS.map((key) => [key, row[key]])) as RunFigures;
  return { ...figures, created_at: spelled(new Date(row.created_at)) };
}

// One spelling per moment, so the server render and the live registry agree on
// the same row: the daemon writes `…20Z`, a re-read Date writes `…20.000Z`. An
// unreadable instant spells as nothing, which the strip renders as no time.
function spelled(at: Date): string {
  return Number.isNaN(at.getTime()) ? "" : at.toISOString();
}

// Recorded activity has no run figures. The latest run comes from the
// remaining server statuses, which also exclude optimistic or queued steers.
const SERVER_STATUSES: ReadonlySet<string> = new Set(Object.values(TURN_STATUS).filter(status => status !== TURN_STATUS.RECORDED));

/**
 * The header and conversation Summary use the newest server row.
 * Choose by the row's own instant, then by the
 * stream entry id — the order the turns list serves, so the strip and the
 * server's first render agree on which row is latest.
 */
export function latestServerTurn(turns: readonly FleetTurn[]): FleetTurn | undefined {
  let newest: FleetTurn | undefined;
  for (const turn of turns) {
    if (turn.actor === ACTOR.CONFIG_RELOAD || !SERVER_STATUSES.has(turn.status)) continue;
    if (newest === undefined || isNewer(turn, newest)) newest = turn;
  }
  // Keep a previous failure in its own reply while a newer message waits for a runner.
  if (newest?.status === TURN_STATUS.FLEET_ERROR && turns.some(turn =>
    turn.status === "optimistic" || (turn.status === THREAD_STATUS.QUEUED && isNewer(turn, newest)))) return undefined;
  return newest;
}

export function latestFigures(turns: readonly FleetTurn[]): RunFigures | null {
  const newest = latestServerTurn(turns);
  if (newest === undefined) return null;
  return {
    status: newest.status,
    failure_label: newest.failureLabel,
    failure_detail: newest.failureDetail,
    created_at: spelled(newest.createdAt),
    tokens: newest.tokens ?? null,
    wall_ms: newest.wallMs ?? null,
    cost_nanos: newest.costNanos ?? null,
  };
}

function isNewer(candidate: FleetTurn, incumbent: FleetTurn): boolean {
  const at = candidate.createdAt.getTime();
  const than = incumbent.createdAt.getTime();
  return at !== than ? at > than : candidate.id > incumbent.id;
}

/** Field-wise equality, so a snapshot keeps its figures' identity across frames
 * that changed nothing the strip shows. */
export function sameFigures(a: RunFigures | null, b: RunFigures | null): boolean {
  if (a === null || b === null) return a === b;
  return RUN_FIGURE_KEYS.every((key) => a[key] === b[key]);
}
