import { describe, expect, it, vi } from "vitest";
import { __resetRegistryForTests, CONNECTION_STATUS, FleetStreams, appendOptimistic, getSnapshot, reconcileServerRows, streams, subscribe } from "@/tests/helpers/fleet-streams";
import { FakeEventSource } from "@/tests/helpers/fake-event-source";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { AGENTSFLEET_TURN_STATUS } from "./fleet-stream-row";
import { setupRegistryTests, row, WS, Z_A, Z_B, NO_SEED, IDLE_RELEASE_MS, sourceAt } from "@/tests/helpers/fleet-stream-registry-fixtures";

setupRegistryTests();

describe("fleet-stream-registry — subscribe lifecycle", () => {
  it("opens a single EventSource per fleetId regardless of subscriber count", () => {
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    const b = subscribe(WS, Z_A, NO_SEED, () => {});
    expect(FakeEventSource.instances.length).toBe(1);
    expect(sourceAt(0).closed).toBe(false);
    a();
    b();
  });

  it("applies render feedback only to the matching live reply", () => {
    const release = subscribe(WS, Z_A, [], () => {});
    const send = (turn_id: string, text: string) => sourceAt(0).emit({
      kind: FRAME_KIND.CHUNK, turn_id, text, text_kind: "answer",
    });
    const reply = (id: string) => getSnapshot(Z_A).turns.find(turn => turn.id === id)?.reply;
    send("slow", "a");
    send("fast", "a");
    vi.advanceTimersByTime(50);
    streams.answerRendered("other", "fast", 1);
    streams.answerRendered(Z_A, "gone", 1);
    streams.answerRendered(Z_A, "slow", 1);
    send("slow", "b");
    send("fast", "b");
    vi.advanceTimersByTime(50);
    expect(reply("slow")).toBe("a");
    expect(reply("fast")).toBe("ab");
    vi.advanceTimersByTime(100);
    expect(reply("slow")).toBe("ab");
    release();
  });

  it("notifies every active listener when the snapshot changes", () => {
    const l1 = vi.fn();
    const l2 = vi.fn();
    const a = subscribe(WS, Z_A, NO_SEED, l1);
    const b = subscribe(WS, Z_A, NO_SEED, l2);
    const es = sourceAt(0);
    es.open();
    es.heartbeat();
    expect(l1).toHaveBeenCalled();
    expect(l2).toHaveBeenCalled();
    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.LIVE);
    a();
    b();
  });
});

describe("fleet-stream-registry — frames that change nothing", () => {
  it("notifies no one for a duplicate or malformed tool frame", () => {
    const listener = vi.fn();
    // A running turn: a settled one drops every tool frame before the registry
    // compares anything, and the silence below would then prove nothing.
    const running = row({ turn_id: "evt_tool", status: AGENTSFLEET_TURN_STATUS.RECEIVED });
    const release = subscribe(WS, Z_A, [running], listener);
    const es = sourceAt(0);
    es.open();
    const opened = listener.mock.calls.length;
    es.emit({ call_id: "read_file", kind: FRAME_KIND.TOOL_CALL_STARTED, turn_id: "evt_tool", name: "read_file", args_redacted: {} });
    es.emit({ call_id: "read_file", status: "succeeded", kind: FRAME_KIND.TOOL_CALL_COMPLETED, turn_id: "evt_tool", name: "read_file", ms: 7 });
    const settled = getSnapshot(Z_A);
    const notified = listener.mock.calls.length;
    expect(notified).toBeGreaterThan(opened);
    es.emit({ call_id: "read_file", status: "succeeded", kind: FRAME_KIND.TOOL_CALL_COMPLETED, turn_id: "evt_tool", name: "read_file", ms: 7 });
    es.emitRaw(JSON.stringify({ call_id: { bad: "name" }, kind: FRAME_KIND.TOOL_CALL_STARTED, turn_id: "evt_tool", name: { bad: "name" } }));
    expect(getSnapshot(Z_A)).toBe(settled);
    expect(listener).toHaveBeenCalledTimes(notified);
    release();
  });
});

describe("fleet-stream-registry — server-rendered seed", () => {
  it("seeds the turn list from the initial rows and sorts ascending", () => {
    const t0 = Date.UTC(2026, 4, 15, 18, 0, 0);
    const t1 = Date.UTC(2026, 4, 15, 18, 30, 0);
    const a = subscribe(WS, Z_A, [
      row({ turn_id: "evt_newer", created_at: new Date(t1).toISOString() }),
      row({ turn_id: "evt_older", created_at: new Date(t0).toISOString() }),
    ], () => {});
    const snap = getSnapshot(Z_A);
    expect(snap.turns.map((e) => e.id)).toEqual(["evt_older", "evt_newer"]);
    a();
  });

  it("keeps a clock-skewed pending row visible after newer settled backfill rows", () => {
    // A pending row carries the client clock. A server backfill can be newer
    // even though the operator just submitted, so the visual tail must retain
    // the pending message and its Working cue after the merge.
    const release = subscribe(WS, Z_A, [], () => {});
    // Pending row stamped in the past (client clock behind the server).
    const tempId = appendOptimistic(Z_A, "buried steer", "steer:pending");
    // A backfill of 260 newer server rows must leave the pending row last.
    const backfill = Array.from({ length: 260 }, (_, i) =>
      row({ turn_id: `srv_${i}`, status: "processed", created_at: new Date(Date.UTC(2026, 4, 15, 18, 0, i)).toISOString() }),
    );
    reconcileServerRows(Z_A, backfill);

    const turns = getSnapshot(Z_A).turns;
    expect(turns.at(-1)?.id).toBe(tempId);
    release();
  });

  it("seeds nothing (no client backfill GET) when initial is empty", () => {
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    expect(getSnapshot(Z_A).turns).toEqual([]);
    // A single cookie-authed SSE connection opens; no bearer-authed fetch.
    expect(FakeEventSource.instances.length).toBe(1);
    a();
  });

  it("ignores the second subscriber's initial rows — the live entry is authoritative", () => {
    const a = subscribe(WS, Z_A, [row({ turn_id: "evt_first" })], () => {});
    const b = subscribe(WS, Z_A, [row({ turn_id: "evt_second" })], () => {});
    const ids = getSnapshot(Z_A).turns.map((e) => e.id);
    expect(ids).toEqual(["evt_first"]);
    a();
    b();
  });

  it("reconciles a refreshed terminal row with its recorded failure outcome", () => {
    const release = subscribe(WS, Z_A, [
      row({ turn_id: "evt_live", status: "received", response_text: null }),
    ], () => {});

    reconcileServerRows(Z_A, [
      row({
        turn_id: "evt_live",
        status: "fleet_error",
        response_text: null,
        failure_label: "startup_posture",
      }),
    ]);

    expect(getSnapshot(Z_A).turns[0]).toMatchObject({
      id: "evt_live",
      status: "fleet_error",
      outcome: "Failed a startup safety check",
    });
    release();
  });

});

describe("fleet-stream-registry — refcount + idle release", () => {
  it("keeps the EventSource alive when one of two subscribers detaches", () => {
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    const b = subscribe(WS, Z_A, NO_SEED, () => {});
    a();
    expect(sourceAt(0).closed).toBe(false);
    b();
  });

  it("starts an idle timer (not an immediate close) when refcount hits zero", () => {
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    a();
    expect(sourceAt(0).closed).toBe(false);
    vi.advanceTimersByTime(IDLE_RELEASE_MS - 1);
    expect(sourceAt(0).closed).toBe(false);
  });

  it("tears the EventSource down once the idle window elapses with no resubscribe", () => {
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    a();
    vi.advanceTimersByTime(IDLE_RELEASE_MS + 1);
    expect(sourceAt(0).closed).toBe(true);
  });

  it("survives a same-fleet revisit within the idle window — no new EventSource", () => {
    // Same-fleet /dashboard ↔ /fleets/[id] round-trip is the load-bearing
    // DX case: the EventSource must NOT reconnect when the user comes back
    // within IDLE_RELEASE_MS.
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    sourceAt(0).open();
    sourceAt(0).heartbeat();
    a();
    vi.advanceTimersByTime(IDLE_RELEASE_MS / 2);
    const b = subscribe(WS, Z_A, NO_SEED, () => {});
    expect(FakeEventSource.instances.length).toBe(1);
    expect(sourceAt(0).closed).toBe(false);
    for (let heartbeat = 0; heartbeat < 4; heartbeat += 1) {
      vi.advanceTimersByTime(IDLE_RELEASE_MS / 2);
      sourceAt(0).heartbeat();
    }
    expect(sourceAt(0).closed).toBe(false);
    b();
  });

  it("opens a fresh EventSource on cross-fleet subscription", () => {
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    const b = subscribe(WS, Z_B, NO_SEED, () => {});
    expect(FakeEventSource.instances.length).toBe(2);
    expect(sourceAt(0).url).toContain(Z_A);
    expect(sourceAt(1).url).toContain(Z_B);
    a();
    b();
  });

  it("clears both a pending reconnect timer and idle timer on teardown", () => {
    // Drive the entry into RECONNECTING (schedules a reconnect timer) and then
    // release its only subscriber (schedules an idle timer). Tearing down while
    // BOTH timers are still pending exercises the two clearTimeout guards in
    // teardown — the reconnecting-then-abandoned tab path.
    const clearSpy = vi.spyOn(globalThis, "clearTimeout");
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    const es = sourceAt(0);
    es.fail();
    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.RECONNECTING);
    a();
    clearSpy.mockClear();
    // __resetRegistryForTests runs teardown directly without advancing timers,
    // so both the reconnect timer and the idle timer are still live.
    __resetRegistryForTests();
    expect(clearSpy).toHaveBeenCalledTimes(2);
    expect(sourceAt(0).closed).toBe(true);
    clearSpy.mockRestore();
  });
});

describe("fleet-stream-registry — non-live archived entries", () => {
  it("adopts a local entry without opening an EventSource and keeps history reconciliation working", () => {
    const first = subscribe(WS, Z_A, [row({ turn_id: "evt_latest", created_at: "2026-05-15T18:30:00Z" })], () => {}, { live: false });
    const second = subscribe(WS, Z_A, NO_SEED, () => {}, { live: false });
    expect(FakeEventSource.instances).toHaveLength(0);
    expect(getSnapshot(Z_A).turns.map((turn) => turn.id)).toEqual(["evt_latest"]);

    reconcileServerRows(Z_A, [row({ turn_id: "evt_earlier", created_at: "2026-05-15T18:00:00Z" })]);
    expect(getSnapshot(Z_A).turns.map((turn) => turn.id)).toEqual(["evt_earlier", "evt_latest"]);
    expect(FakeEventSource.instances).toHaveLength(0);
    first();
    second();
  });

  it("honors a non-live registry default for subscribers that omit live options", () => {
    const archivedStreams = new FleetStreams({ live: false });
    const release = archivedStreams.subscribe(WS, Z_A, [row({ turn_id: "evt_archived" })], () => {});
    expect(FakeEventSource.instances).toHaveLength(0);
    expect(archivedStreams.getSnapshot(Z_A).turns.map((turn) => turn.id)).toEqual(["evt_archived"]);
    release();
    archivedStreams.close();
  });

  it("closes an active stream without discarding the local entry when a fleet transitions to archived", () => {
    const releaseLive = subscribe(WS, Z_A, [row({ turn_id: "evt_seed" })], () => {}, { live: true });
    const source = sourceAt(0);
    source.open();
    source.heartbeat();
    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.LIVE);

    const releaseArchived = subscribe(WS, Z_A, NO_SEED, () => {}, { live: false });
    expect(source.closed).toBe(true);
    expect(FakeEventSource.instances).toHaveLength(1);
    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.CONNECTING);
    expect(getSnapshot(Z_A).turns.map((turn) => turn.id)).toEqual(["evt_seed"]);

    reconcileServerRows(Z_A, [row({ turn_id: "evt_older", created_at: "2026-05-15T18:00:00Z" })]);
    expect(getSnapshot(Z_A).turns.map((turn) => turn.id)).toEqual(["evt_older", "evt_seed"]);
    releaseLive();
    releaseArchived();
  });
});
