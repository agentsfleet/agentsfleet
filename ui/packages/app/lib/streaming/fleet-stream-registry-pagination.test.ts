import { describe, expect, it, vi } from "vitest";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { FAST_RECONNECT_ATTEMPTS } from "./fleet-stream-reconnect";
import { getSnapshot, retryConnection, streams, subscribe } from "@/tests/helpers/fleet-streams";
import { setupRegistryTests, sourceAt, row, WS, Z_A, NO_SEED } from "@/tests/helpers/fleet-stream-registry-fixtures";
import { setupBackfillTests, SEED_AT_MS, MISSED_AT_MS, OUTAGE_NEWEST_MS, OUTAGE_UNREACHABLE_MS, SEED_OVERLAP_ROW, fetchSpy, pageWith, descRows, queryOf, flushBackfill, reconnect, reconnectAgain } from "@/tests/helpers/fleet-stream-backfill-fixtures";

setupRegistryTests();
setupBackfillTests();

describe("fleet-stream-registry — pagination", () => {
  it("test_registry_backfill_paginates_to_anchor — an outage longer than one page walks next_cursor until a page reaches the anchor", async () => {
    // Page 1 is the NEWEST slice of the window (upstream orders created_at
    // DESC) and is full → next_cursor set. Without following it, evt_oldest
    // (published early in the outage) would be lost in a mid-timeline hole.
    fetchSpy.mockResolvedValueOnce(
      pageWith(descRows(["evt_newest", "evt_mid"], OUTAGE_NEWEST_MS), "cursor_page2"),
    );
    fetchSpy.mockResolvedValueOnce(
      pageWith(descRows(["evt_oldest"], MISSED_AT_MS), null),
    );
    const a = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    reconnect();
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(getSnapshot(Z_A).turns.map((e) => e.id)).toEqual([
      "evt_seed",
      "evt_oldest",
      "evt_mid",
      "evt_newest",
    ]);
    a();
  });

  it("starts at the newest message page and follows its cursor", async () => {
    fetchSpy.mockResolvedValueOnce(
      pageWith(descRows(["evt_a", "evt_b"], OUTAGE_NEWEST_MS), "cursor_page2"),
    );
    fetchSpy.mockResolvedValueOnce(
      pageWith(descRows(["evt_c"], MISSED_AT_MS), null),
    );
    const a = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    reconnect();
    await flushBackfill();
    expect([...queryOf(0)]).toEqual([]);
    expect([...queryOf(1)]).toEqual([["starting_after", "cursor_page2"]]);
    a();
  });

  it("test_registry_backfill_empty_timeline_single_page — no anchor means exactly one page, never pagination", async () => {
    // A full page with a next_cursor would tempt the walk; with no anchor to
    // walk back to, following it would drag in the fleet's whole history.
    fetchSpy.mockResolvedValueOnce(
      pageWith(descRows(["evt_first_ever"], SEED_AT_MS), "cursor_page2"),
    );
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    reconnect();
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(getSnapshot(Z_A).turns.map((e) => e.id)).toEqual(["evt_first_ever"]);
    expect(getSnapshot(Z_A).recoveredCursor).toBe("cursor_page2");
    a();
  });

  it("test_registry_backfill_walks_past_old_page_budget — fifteen pages above the anchor are all read, then a repeated cursor fails the window", async () => {
    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
    const PAGES = 15;
    // Every page newer than the anchor: the walk reads every one the server
    // offers, past the ten it used to stop at, until a cursor repeats.
    for (let i = 0; i < PAGES; i += 1) {
      fetchSpy.mockResolvedValueOnce(
        pageWith(descRows([`evt_${i}`], OUTAGE_UNREACHABLE_MS), `cursor_${i}`),
      );
    }
    fetchSpy.mockResolvedValueOnce(pageWith(descRows(["evt_again"], OUTAGE_UNREACHABLE_MS), "cursor_0"));
    const a = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    reconnect();
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(PAGES + 1);
    expect(warnSpy).toHaveBeenCalledWith(
      "fleet-stream backfill failed",
      "recovery repeated page cursor cursor_0",
    );
    warnSpy.mockRestore();
    a();
  });

  it("test_registry_backfill_midpage_failure_keeps_watermark — a failure on page 2 leaves the watermark at the anchor so the next reconnect retries", async () => {
    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
    fetchSpy.mockResolvedValueOnce(
      pageWith(descRows(["evt_newest"], OUTAGE_NEWEST_MS), "cursor_page2"),
    );
    fetchSpy.mockResolvedValueOnce({ ok: false, status: 503 });
    fetchSpy.mockResolvedValueOnce(pageWith([SEED_OVERLAP_ROW]));
    const a = subscribe(WS, Z_A, [row({ turn_id: "evt_seed", created_at: new Date(SEED_AT_MS).toISOString() })], () => {});
    const es1 = reconnect();
    await flushBackfill();
    // Page 1's rows are merged (id-dedupe makes the retry idempotent), but the
    // watermark must NOT have advanced past the unrecovered remainder.
    expect(getSnapshot(Z_A).turns.map((e) => e.id)).toContain("evt_newest");
    reconnectAgain(es1);
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(3);
    expect(getSnapshot(Z_A).turns.map(turn => turn.id)).toContain(SEED_OVERLAP_ROW.turn_id);
    warnSpy.mockRestore();
    a();
  });

  it("test_registry_backfill_empty_timeline_requests_recent — a reconnect with no last-seen turn fetches the most-recent bounded page", async () => {
    fetchSpy.mockResolvedValueOnce(
      pageWith([row({ turn_id: "evt_first_ever", created_at: new Date(SEED_AT_MS).toISOString() })]),
    );
    const a = subscribe(WS, Z_A, NO_SEED, () => {});
    reconnect();
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const url = String(fetchSpy.mock.calls[0]?.[0]);
    expect(url).not.toContain("since=");
    expect(url).not.toContain("starting_after=");
    expect(url).not.toContain("limit=");
    expect(getSnapshot(Z_A).turns.map((e) => e.id)).toEqual(["evt_first_ever"]);
    a();
  });
});

describe("gap recovery without a reconnect", () => {
  function openGap() {
    subscribe(WS, Z_A, [row()], () => {});
    const es = sourceAt(0);
    es.open();
    es.heartbeat();
    es.emit({kind: FRAME_KIND.CATCHING_UP, dropped: 1});
    return es;
  }

  it("retries from the original watermark while live and deduplicates a partial page", async () => {
    const first = pageWith(descRows(["newest"], OUTAGE_NEWEST_MS), "page-two");
    fetchSpy.mockResolvedValueOnce(first).mockResolvedValueOnce({ok: false, status: 503})
      .mockResolvedValueOnce(first).mockResolvedValueOnce(pageWith([SEED_OVERLAP_ROW]));
    const es = openGap();
    await flushBackfill();
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    await vi.advanceTimersToNextTimerAsync();
    expect(fetchSpy).toHaveBeenCalledTimes(4);
    expect(getSnapshot(Z_A).turns.map(turn => turn.id)).toEqual(["evt_in_seed_overlap", "evt_seed", "newest"]);
    expect(es.closed).toBe(false);
  });

  it.each([408, 429])("retries a transient HTTP %i without waiting for another gap", async status => {
    fetchSpy.mockResolvedValueOnce({ok: false, status}).mockResolvedValueOnce(pageWith([SEED_OVERLAP_ROW]));
    openGap();
    await flushBackfill();
    expect(getSnapshot(Z_A).historyRecovery).toBeNull();
    await vi.advanceTimersToNextTimerAsync();
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(getSnapshot(Z_A).turns.map(turn => turn.id)).toContain(SEED_OVERLAP_ROW.turn_id);
  });

  it("offers a manual retry instead of repeatedly fetching refused or mismatched history", async () => {
    fetchSpy.mockResolvedValueOnce({ok: false, status: 403})
      .mockResolvedValueOnce(pageWith([row({turn_id: "foreign", fleet_id: "other"})]));
    openGap();
    await flushBackfill();
    expect(getSnapshot(Z_A).historyRecovery).toBe("failed");
    await vi.advanceTimersByTimeAsync(5_000);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    retryConnection(Z_A);
    await flushBackfill();
    expect(getSnapshot(Z_A).historyRecovery).toBe("failed");
    expect(getSnapshot(Z_A).turns.map(turn => turn.id)).toEqual(["evt_seed"]);
  });

  it("silently abandons an aborted read after close", async () => {
    const response = Promise.withResolvers<unknown>();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    fetchSpy.mockReturnValueOnce(response.promise);
    openGap();
    streams.close();
    response.reject(new DOMException("aborted", "AbortError"));
    await flushBackfill();
    expect(warn).not.toHaveBeenCalled();
    warn.mockRestore();
  });

  it("says messages may be missing after the fast attempts, and recovers the same gap by itself however late", async () => {
    fetchSpy.mockRejectedValue(new Error("unavailable"));
    const es = openGap();
    await flushBackfill();
    for (let i = 0; i < FAST_RECONNECT_ATTEMPTS; i++) {
      es.heartbeat();
      await vi.advanceTimersToNextTimerAsync();
    }
    expect(fetchSpy).toHaveBeenCalledTimes(1 + FAST_RECONNECT_ATTEMPTS);
    expect(getSnapshot(Z_A).historyRecovery).toBe("retrying");
    // Ten more minutes of the same outage: one read every half minute.
    for (let i = 0; i < 20; i++) {
      for (let quiet = 0; quiet < 2; quiet++) { await vi.advanceTimersByTimeAsync(15_000); es.heartbeat(); }
    }
    expect(fetchSpy).toHaveBeenCalledTimes(21 + FAST_RECONNECT_ATTEMPTS);
    expect(getSnapshot(Z_A).historyRecovery).toBe("retrying");
    fetchSpy.mockResolvedValueOnce(pageWith([SEED_OVERLAP_ROW]));
    await vi.advanceTimersByTimeAsync(30_000);
    await flushBackfill();
    expect(getSnapshot(Z_A).historyRecovery).toBeNull();
    expect(getSnapshot(Z_A).turns.map(turn => turn.id)).toContain(SEED_OVERLAP_ROW.turn_id);
    expect(es.closed).toBe(false);
  });

  it.each(["revoke", "close"])("cancels a pending retry on %s", async action => {
    fetchSpy.mockRejectedValue(new Error("unavailable"));
    const es = openGap();
    await flushBackfill();
    if (action === "revoke") es.revokeAccess();
    else streams.close();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
  });

  it("discards an in-flight page after revocation, even if the fleet is mounted again", async () => {
    const response = Promise.withResolvers<unknown>();
    fetchSpy.mockReturnValueOnce(response.promise);
    const es = openGap();
    es.revokeAccess();
    subscribe(WS, Z_A, NO_SEED, () => {});
    response.resolve(pageWith([SEED_OVERLAP_ROW]));
    await flushBackfill();
    expect(getSnapshot(Z_A).turns.map(turn => turn.id)).toEqual(["evt_seed"]);
    expect(fetchSpy.mock.calls[0]?.[1]?.signal.aborted).toBe(true);
  });
});
