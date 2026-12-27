import { describe, expect, it, vi } from "vitest";
import {
  CONNECTION_STATUS,
  getSnapshot,
  retryConnection,
  subscribe,
} from "@/tests/helpers/fleet-streams";
import { FakeEventSource } from "@/tests/helpers/fake-event-source";
import { setupRegistryTests, sourceAt } from "@/tests/helpers/fleet-stream-registry-fixtures";

const FLEET_ID = "fleet_retry";

setupRegistryTests();

function failCurrentConnection() {
  sourceAt(-1).fail();
}

describe("fleet stream retry lifecycle", () => {
  it("ignores a manual retry for a fleet without a stream entry", () => {
    retryConnection("missing-fleet");
    expect(FakeEventSource.instances).toHaveLength(0);
  });

  it("deduplicates repeated errors from one connection", () => {
    const unsubscribe = subscribe("ws_1", FLEET_ID, [], () => {});
    const source = sourceAt(0);
    source.fail();
    source.fail();
    vi.runOnlyPendingTimers();
    expect(FakeEventSource.instances).toHaveLength(2);
    unsubscribe();
  });

  it("keeps an immediate retry in progress when the operator reopens the fleet", () => {
    const unsubscribe = subscribe("ws_1", FLEET_ID, [], () => {});
    for (let attempt = 0; attempt < 6; attempt += 1) {
      failCurrentConnection();
      vi.runOnlyPendingTimers();
    }
    expect(getSnapshot(FLEET_ID).connectionStatus).toBe(CONNECTION_STATUS.OFFLINE);
    const beforeRetry = FakeEventSource.instances.length;
    retryConnection(FLEET_ID);
    expect(getSnapshot(FLEET_ID).connectionStatus).toBe(CONNECTION_STATUS.RECONNECTING);
    expect(FakeEventSource.instances).toHaveLength(beforeRetry + 1);
    unsubscribe();
    const release = subscribe("ws_1", FLEET_ID, [], () => {});
    expect(getSnapshot(FLEET_ID).connectionStatus).toBe(CONNECTION_STATUS.RECONNECTING);
    expect(FakeEventSource.instances).toHaveLength(beforeRetry + 1);
    release();
  });

  it("cancels a scheduled reconnect before retrying immediately", () => {
    const unsubscribe = subscribe("ws_1", FLEET_ID, [], () => {});
    failCurrentConnection();
    expect(getSnapshot(FLEET_ID).connectionStatus).toBe(CONNECTION_STATUS.RECONNECTING);
    retryConnection(FLEET_ID);
    vi.runOnlyPendingTimers();
    expect(FakeEventSource.instances).toHaveLength(2);
    unsubscribe();
  });
});
