import { describe, expect, it, vi } from "vitest";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { setTurnDetailReader } from "./fleet-stream-reply-registry";
import { appendOptimistic, CONNECTION_STATUS, discardOptimistic, getSnapshot, reconcileOptimistic, retryConnection, subscribe } from "@/tests/helpers/fleet-streams";
import { OFFLINE_RETRY_MS } from "./fleet-stream-reconnect";
import { FakeEventSource } from "@/tests/helpers/fake-event-source";
import { NO_SEED, WS, Z_A, row, setupRegistryTests, sourceAt } from "@/tests/helpers/fleet-stream-registry-fixtures";

// Past every fast attempt and one unhurried retry: a reconnect would have
// opened a second stream inside this.
const PAST_EVERY_RETRY_MS = OFFLINE_RETRY_MS * 2;

setupRegistryTests();

// A removed member's stream ends with `access_revoked`, and the daemon refuses
// the next request the same way, so knocking again only spends requests.
describe("fleet-stream-registry — access revoked", () => {
  it.each(["accepted", "refused", "replayed after reopening"])("retires replies held at revocation when a send is %s", async result => {
    const read = vi.fn().mockResolvedValue({ok: false, status: 403});
    setTurnDetailReader(read);
    const release = subscribe(WS, Z_A, [row()], () => {});
    const source = sourceAt(0);
    const actor = "steer:operator";
    const turnId = "evt_held";
    const temp = appendOptimistic(Z_A, "Check", "steer:pending", actor);
    source.emit({kind: FRAME_KIND.TURN_RECEIVED, turn_id: turnId, actor});
    source.emit({kind: FRAME_KIND.CHUNK, turn_id: turnId, text_kind: "answer", text: "Draft"});
    source.emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: turnId, status: "processed"});
    expect(getSnapshot(Z_A).turns.at(-1)?.id).toBe(temp);
    source.revokeAccess();
    expect(appendOptimistic(Z_A, "Denied", "steer:pending", actor)).toBe("");
    const reopen = result === "replayed after reopening";
    const releaseNext = reopen ? subscribe(WS, Z_A, NO_SEED, () => {}) : undefined;
    if (reopen) sourceAt(1).open();
    const before = getSnapshot(Z_A);
    if (result === "refused") discardOptimistic(Z_A, temp);
    else reconcileOptimistic(Z_A, temp, turnId, reopen);
    await vi.advanceTimersByTimeAsync(0);
    expect(read).not.toHaveBeenCalled();
    expect(getSnapshot(Z_A)).toBe(before);
    expect(getSnapshot(Z_A).turns).toMatchObject([{id: "evt_seed", reply: "seed body"}]);
    if (reopen) {
      const fresh = appendOptimistic(Z_A, "New", "steer:pending", actor);
      sourceAt(1).emit({kind: FRAME_KIND.TURN_RECEIVED, turn_id: "evt_new", actor});
      sourceAt(1).emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: "evt_new", status: "processed", final_reply: "Fresh answer"});
      reconcileOptimistic(Z_A, fresh, "evt_new", false);
      expect(getSnapshot(Z_A).turns.map(turn => turn.reply)).toEqual(["seed body", "Fresh answer"]);
    }
    releaseNext?.();
    release();
    setTurnDetailReader(null);
  });

  it("discards a saved reply from before revocation even if the fleet reopens before the read resolves", async () => {
    const saved = row({turn_id: "evt_pending", actor: "steer:operator", response_text: "delayed saved reply"});
    const waiter = Promise.withResolvers<{ok: true; data: typeof saved}>();
    const read = vi.fn(() => waiter.promise);
    setTurnDetailReader(read);
    const release = subscribe(WS, Z_A, NO_SEED, () => {});
    const source = sourceAt(0);
    source.open();
    source.emit({kind: FRAME_KIND.TURN_RECEIVED, turn_id: saved.turn_id, actor: saved.actor, event_type: "chat", message: "Check the build"});
    source.emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: saved.turn_id, status: "processed"});
    expect(read).toHaveBeenCalledExactlyOnceWith(WS, Z_A, saved.turn_id, expect.objectContaining({aborted: false}));
    source.revokeAccess();
    expect(read).toHaveBeenCalledWith(WS, Z_A, saved.turn_id, expect.objectContaining({aborted: true}));
    release();
    const releaseNext = subscribe(WS, Z_A, NO_SEED, () => {});
    sourceAt(1).open();
    const before = getSnapshot(Z_A).turns;
    waiter.resolve({ok: true, data: saved});
    await vi.advanceTimersByTimeAsync(1);
    expect(getSnapshot(Z_A).turns).toBe(before);
    releaseNext();
    setTurnDetailReader(null);
  });

  it("cancels the pending saved reply retry when access ends", async () => {
    const read = vi.fn().mockResolvedValue({ok: false, status: 401});
    setTurnDetailReader(read);
    const release = subscribe(WS, Z_A, NO_SEED, () => {});
    const source = sourceAt(0);
    source.open();
    source.emit({kind: FRAME_KIND.TURN_COMPLETE, turn_id: "waiting", status: "processed"});
    await vi.advanceTimersByTimeAsync(0);
    expect(read).toHaveBeenCalledTimes(1);
    source.revokeAccess();
    expect(vi.getTimerCount()).toBe(0);
    release();
    setTurnDetailReader(null);
  });

  it("should close the stream, never reconnect, and report that access is gone", async () => {
    const release = subscribe(WS, Z_A, NO_SEED, () => {});
    const source = sourceAt(0);
    source.open();

    source.revokeAccess();
    source.fail();
    await vi.advanceTimersByTimeAsync(PAST_EVERY_RETRY_MS);

    expect(source.closed).toBe(true);
    expect(FakeEventSource.instances).toHaveLength(1);
    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.REVOKED);
    release();
  });

  it("should open nothing for the tab returning, the network returning, or the operator's retry", async () => {
    const release = subscribe(WS, Z_A, NO_SEED, () => {});
    sourceAt(0).open();
    sourceAt(0).revokeAccess();

    document.dispatchEvent(new Event("visibilitychange"));
    window.dispatchEvent(new Event("online"));
    retryConnection(Z_A);
    await vi.advanceTimersByTimeAsync(PAST_EVERY_RETRY_MS);

    expect(FakeEventSource.instances).toHaveLength(1);
    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.REVOKED);
    release();
  });

  it("should not let a stream it already replaced end the one that took over", async () => {
    const release = subscribe(WS, Z_A, NO_SEED, () => {});
    const replaced = sourceAt(0);
    replaced.open();
    replaced.fail();
    await vi.advanceTimersByTimeAsync(OFFLINE_RETRY_MS);
    const current = sourceAt(1);
    current.open();
    current.heartbeat();

    replaced.revokeAccess();

    expect(current.closed).toBe(false);
    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.LIVE);
    release();
  });
});

// An owner who removes a teammate can invite them back. The page they return to
// is a new mount, and it must ask again rather than inherit the closed stream.
describe("fleet-stream-registry — access restored", () => {
  it("should open a fresh stream when a view mounts on a revoked entry inside the idle window", async () => {
    const releaseFirst = subscribe(WS, Z_A, NO_SEED, () => {});
    sourceAt(0).open();
    sourceAt(0).revokeAccess();
    releaseFirst();

    const releaseSecond = subscribe(WS, Z_A, NO_SEED, () => {});
    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.CONNECTING);
    expect(FakeEventSource.instances).toHaveLength(2);
    sourceAt(1).open();
    sourceAt(1).heartbeat();

    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.LIVE);
    releaseSecond();
  });

  it("should restore the network-online signal, so the reopened stream recovers like a new one", async () => {
    const releaseFirst = subscribe(WS, Z_A, NO_SEED, () => {});
    sourceAt(0).open();
    sourceAt(0).revokeAccess();
    releaseFirst();
    const releaseSecond = subscribe(WS, Z_A, NO_SEED, () => {});
    sourceAt(1).open();
    sourceAt(1).fail();

    window.dispatchEvent(new Event("online"));

    expect(FakeEventSource.instances).toHaveLength(3);
    releaseSecond();
  });

  it("should settle back on revoked, with no retry, when the caller is still removed", async () => {
    const releaseFirst = subscribe(WS, Z_A, NO_SEED, () => {});
    sourceAt(0).open();
    sourceAt(0).revokeAccess();
    releaseFirst();

    const releaseSecond = subscribe(WS, Z_A, NO_SEED, () => {});
    sourceAt(1).revokeAccess();
    await vi.advanceTimersByTimeAsync(PAST_EVERY_RETRY_MS);

    expect(FakeEventSource.instances).toHaveLength(2);
    expect(getSnapshot(Z_A).connectionStatus).toBe(CONNECTION_STATUS.REVOKED);
    releaseSecond();
  });

  it("should not reopen for a second listener while the stream is live", () => {
    const releaseFirst = subscribe(WS, Z_A, NO_SEED, () => {});
    sourceAt(0).open();
    const releaseSecond = subscribe(WS, Z_A, NO_SEED, () => {});

    expect(FakeEventSource.instances).toHaveLength(1);
    releaseFirst();
    releaseSecond();
  });
});
