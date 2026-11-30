import { describe, expect, it, vi } from "vitest";
import { getSnapshot, subscribe } from "@/tests/helpers/fleet-streams";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { setupRegistryTests, row, WS, Z_A, sourceAt } from "@/tests/helpers/fleet-stream-registry-fixtures";
import { setupBackfillTests, RECONNECT_ADVANCE_MS, SEED_AT_MS, MISSED_AT_MS, SEED_OVERLAP_ROW, fetchSpy, pageWith, flushBackfill, reconnect, reconnectAgain } from "@/tests/helpers/fleet-stream-backfill-fixtures";

setupRegistryTests();
setupBackfillTests();

describe("fleet-stream-registry — watermark", () => {
  it("advances the watermark only via successful backfill pages", async () => {
    fetchSpy.mockResolvedValueOnce(
      pageWith([row({ turn_id: "evt_missed", created_at: new Date(MISSED_AT_MS).toISOString() })]),
    );
    fetchSpy.mockResolvedValueOnce(pageWith([SEED_OVERLAP_ROW]));
    const a = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    const es1 = reconnect();
    await flushBackfill();
    reconnectAgain(es1);
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(getSnapshot(Z_A).turns.map(turn => turn.id)).toEqual(["evt_seed", "evt_missed"]);
    a();
  });

  it("a live client-stamped frame never advances the watermark", async () => {
    fetchSpy.mockResolvedValueOnce(pageWith([SEED_OVERLAP_ROW]));
    const a = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    const es0 = sourceAt(0);
    es0.open();
    es0.heartbeat();
    es0.emit({
      kind: FRAME_KIND.TURN_RECEIVED,
      turn_id: "evt_live",
      actor: "fleet",
    });
    es0.fail();
    vi.advanceTimersByTime(RECONNECT_ADVANCE_MS);
    const es1 = sourceAt(1);
    es1.open();
    es1.heartbeat();
    await flushBackfill();
    expect(getSnapshot(Z_A).turns.map(turn => turn.id)).toContain(SEED_OVERLAP_ROW.turn_id);
    a();
  });

  it("a failed backfill does not advance the watermark — the next reconnect retries the same window", async () => {
    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
    fetchSpy.mockRejectedValueOnce(new Error("network drop"));
    fetchSpy.mockResolvedValueOnce(pageWith([SEED_OVERLAP_ROW]));
    const a = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    const es1 = reconnect();
    await flushBackfill();
    reconnectAgain(es1);
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(getSnapshot(Z_A).turns.map(turn => turn.id)).toContain(SEED_OVERLAP_ROW.turn_id);
    warnSpy.mockRestore();
    a();
  });

  it("holds a single backfill in flight across overlapping reconnect opens, then walks once more", async () => {
    const pendingFetch = Promise.withResolvers<unknown>();
    fetchSpy.mockReturnValueOnce(pendingFetch.promise);
    fetchSpy.mockResolvedValueOnce(pageWith([]));
    const a = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    const es1 = reconnect();
    reconnectAgain(es1);
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    // The second open may have lost frames after the first walk read its
    // window, so one more walk follows it.
    pendingFetch.resolve(pageWith([]));
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    a();
  });


});
