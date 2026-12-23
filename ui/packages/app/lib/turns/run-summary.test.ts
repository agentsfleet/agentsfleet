import { describe, expect, it } from "vitest";
import { EVENTS } from "@/lib/analytics/events";
import type { TurnDetail, TurnRow } from "@/lib/api/turns";
import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { THREAD_STATUS } from "./turn-summary";
import { buildRunSummary, figuresOfRow, latestFigures, sameFigures } from "./run-summary";

const STATUS_ACTIVE = "active";
const PENDING = 3;
// Instants for the ordering cases: two rows share TIED_AT, so the tie-break on
// the stream entry id is what the test reaches.
const OLDER_AT = 1_000;
const TIED_AT = 2_000;
const OPTIMISTIC_AT = 9_000;

function row(over: Partial<TurnRow> = {}): TurnRow {
  return {
    turn_id: "evt_1",
    fleet_id: "agt_1",
    workspace_id: "ws_1",
    actor: "cron:*",
    event_type: "cron",
    status: "processed",
    tokens: 1500,
    wall_ms: 12_000,
    failure_label: null,
    failure_detail: null,
    resumes_turn_id: null,
    cost_nanos: "40000000",
    created_at: "2023-11-14T22:13:20Z",
    updated_at: "2023-11-14T22:13:20Z",
    ...over,
  };
}

/** The thread's row is the list row plus the two bodies the strip ignores. */
function turn(over: Partial<TurnRow> = {}): TurnDetail {
  return { ...row(over), request_json: "{}", response_text: "done", tool_calls: null };
}

function fleetTurn(over: Partial<FleetTurn> = {}): FleetTurn {
  return {
    id: "evt_1",
    role: "system",
    actor: "cron:*",
    text: "",
    reply: "",
    outcome: "",
    failureLabel: null,
    failureDetail: null,
    createdAt: new Date(1_700_000_000_000),
    status: "processed",
    tokens: 1500,
    wallMs: 12_000,
    costNanos: "40000000",
    ...over,
  };
}

describe("buildRunSummary", () => {
  it("keeps configuration notices out of the latest run figures", () => {
    const change = row({actor: "config_reload", event_type: EVENTS.model_changed});
    expect(buildRunSummary(STATUS_ACTIVE, {items: [change, row()]}, 0).latest).toEqual(figuresOfRow(row()));
    expect(buildRunSummary(STATUS_ACTIVE, {items: [change]}, 0).latest).toBeNull();
    const notice = fleetTurn({actor: "config_reload", createdAt: new Date(OPTIMISTIC_AT)});
    expect(latestFigures([fleetTurn(), notice])).toEqual(latestFigures([fleetTurn()]));
    expect(latestFigures([notice])).toBeNull();
  });
  it("the thread page and a live row build the same figures", () => {
    const fromThread = buildRunSummary(STATUS_ACTIVE, { items: [turn(), turn({ turn_id: "evt_0" })] }, PENDING);
    // The bodies ride along on the thread row but never reach the strip, and
    // the registry's view of the same row reads identically.
    expect(fromThread.latest).toEqual(figuresOfRow(row()));
    expect(fromThread.latest).toEqual(latestFigures([fleetTurn()]));
    expect(fromThread.pendingApprovals).toBe(PENDING);
    expect(fromThread.latestAvailable).toBe(true);
  });

  it("a message waiting for a runner is not the fleet's latest run", () => {
    const waiting = turn({ turn_id: "evt_2", status: THREAD_STATUS.QUEUED, actor: "steer:user_bob" });
    const summary = buildRunSummary(STATUS_ACTIVE, { items: [waiting, turn()] }, 0);
    expect(summary.latest).toEqual(figuresOfRow(row()));
    // Live, the same: the waiting row never becomes the strip's latest.
    expect(latestFigures([fleetTurn(), fleetTurn({ id: "evt_2", status: THREAD_STATUS.QUEUED })])).toEqual(
      latestFigures([fleetTurn()]),
    );
    // A page holding only waiting messages has no run yet.
    expect(buildRunSummary(STATUS_ACTIVE, { items: [waiting] }, 0).latest).toBeNull();
  });

  it("keeps the last failure out of the current status while a new file is queued", () => {
    const failed = fleetTurn({status:"fleet_error"});
    const waiting = fleetTurn({id:"evt_2", status:"queued", uploads:[{id:"upload",name:"file",size_bytes:1,media_type:"text/plain"}]});
    expect(latestFigures([failed, {...waiting, status:"optimistic"}])).toBeNull();
    expect(latestFigures([failed, waiting])).toBeNull();
    expect(buildRunSummary(STATUS_ACTIVE, {items: [row({status:"queued"}), row({status:"fleet_error"})]}, 0).latest).toBeNull();
    expect(latestFigures([failed, {...waiting, status:"received"}])?.status).toBe("received");
    expect(latestFigures([failed, {...waiting, status:"fleet_error"}])?.status).toBe("fleet_error");
  });

  it("a failed read is unavailable, an empty read is empty — never the same thing", () => {
    expect(buildRunSummary(STATUS_ACTIVE, null, 0)).toEqual({
      status: STATUS_ACTIVE,
      latest: null,
      latestAvailable: false,
      pendingApprovals: 0,
    });
    const empty = buildRunSummary(STATUS_ACTIVE, { items: [] }, 0);
    expect(empty.latest).toBeNull();
    expect(empty.latestAvailable).toBe(true);
  });
});

describe("latestFigures", () => {
  it("picks the newest server row by instant, then by stream entry id", () => {
    const older = fleetTurn({ id: "1725000000000-0", createdAt: new Date(OLDER_AT), tokens: 1 });
    const tied = fleetTurn({ id: "1725000000000-1", createdAt: new Date(TIED_AT), tokens: 2 });
    const newest = fleetTurn({ id: "1725000000000-2", createdAt: new Date(TIED_AT), tokens: 3 });
    expect(latestFigures([newest, older, tied])?.tokens).toBe(3);
  });

  it("skips the row the browser made: an optimistic steer", () => {
    const server = fleetTurn({ id: "srv", createdAt: new Date(OLDER_AT) });
    const optimistic = fleetTurn({ id: "optim-1", status: "optimistic", createdAt: new Date(OPTIMISTIC_AT) });
    expect(latestFigures([server, optimistic])?.created_at).toBe(new Date(OLDER_AT).toISOString());
    expect(latestFigures([optimistic])).toBeNull();
    expect(latestFigures([])).toBeNull();
  });

  it("spells an unreadable instant as no time on both paths, never throwing", () => {
    expect(latestFigures([fleetTurn({ createdAt: new Date(Number.NaN) })])?.created_at).toBe("");
    expect(figuresOfRow(row({ created_at: "not-an-instant" })).created_at).toBe("");
  });

  it("a row with no figures yet reads as unknown, never as zero", () => {
    const opened = fleetTurn({ tokens: undefined, wallMs: undefined, costNanos: undefined, status: "received" });
    expect(latestFigures([opened])).toMatchObject({ tokens: null, wall_ms: null, cost_nanos: null });
  });
});

describe("sameFigures", () => {
  it("compares field by field, and null only equals null", () => {
    expect(sameFigures(figuresOfRow(row()), figuresOfRow(row()))).toBe(true);
    expect(sameFigures(figuresOfRow(row()), figuresOfRow(row({ tokens: 1 })))).toBe(false);
    expect(sameFigures(null, null)).toBe(true);
    expect(sameFigures(null, figuresOfRow(row()))).toBe(false);
  });
});
