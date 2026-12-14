import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const io = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock("./e2e/acceptance/fixtures/api-client", () => ({ clientFor: () => ({ get: io.get }) }));
import { probeRunnerHeartbeatAdvances } from "./e2e/acceptance/fixtures/preflight";

const BEAT = {
  whole: "2026-10-21T00:00:00Z",
  tenth: "2026-10-21T00:00:00.1Z",
  tenthPadded: "2026-10-21T00:00:00.100Z",
  later: "2026-10-21T00:00:00.11Z",
  raceStart: "2026-12-14T09:19:13.341Z",
  raceNext: "2026-12-14T09:19:28.342Z",
};
const INVALID_BEAT = "not-a-date";
const STALLED_DIAGNOSIS = "the selected runner heartbeat did not advance";
const OFFLINE_DIAGNOSIS = "the selected runner did not remain online";
const observation = (lastSeen: string, liveness = "online") => ({
  items: [{ id: "candidate-runner", liveness, last_seen_at: lastSeen }],
});

beforeEach(() => {
  vi.resetAllMocks();
  vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());

describe("runner heartbeat preflight", () => {
  it.each([
    [BEAT.whole, BEAT.tenth],
    [BEAT.tenth, BEAT.later],
  ])("should accept chronological advancement from %s to %s", async (first, second) => {
    io.get.mockResolvedValueOnce(observation(first)).mockResolvedValueOnce(observation(second));
    const check = expect(probeRunnerHeartbeatAdvances()).resolves.toBeUndefined();
    await Promise.all([check, vi.runAllTimersAsync()]);
    expect(io.get).toHaveBeenCalledTimes(2);
  });

  it("should pass when the heartbeat advances on the second re-read", async () => {
    io.get
      .mockResolvedValueOnce(observation(BEAT.whole))
      .mockResolvedValueOnce(observation(BEAT.whole))
      .mockResolvedValueOnce(observation(BEAT.tenth));
    const check = expect(probeRunnerHeartbeatAdvances()).resolves.toBeUndefined();
    await Promise.all([check, vi.runAllTimersAsync()]);
    expect(io.get).toHaveBeenCalledTimes(3);
  });

  it("should pass when the heartbeat advances just before the 30s limit", async () => {
    io.get.mockImplementation(async () => {
      const elapsedMs = Date.now() - startMs;
      return observation(elapsedMs >= 27_000 ? BEAT.later : BEAT.whole);
    });
    const startMs = Date.now();
    const check = expect(probeRunnerHeartbeatAdvances()).resolves.toBeUndefined();
    await Promise.all([check, vi.runAllTimersAsync()]);
    expect(Date.now() - startMs).toBeLessThanOrEqual(30_000);
    expect(io.get.mock.calls.length).toBeGreaterThan(2);
  });

  it("should pass across the 0-3s race after a 15s runner heartbeat", async () => {
    // Reproduces deploy (dev) run 49223800357: first read lands 1s after a
    // 15s beat, so reads through 12s still see 09:19:13.341Z and the next
    // beat lands at 14s (observed on the 15s re-read).
    const startMs = Date.now();
    io.get.mockImplementation(async () => {
      const elapsedMs = Date.now() - startMs;
      return observation(elapsedMs >= 14_000 ? BEAT.raceNext : BEAT.raceStart);
    });
    const check = expect(probeRunnerHeartbeatAdvances()).resolves.toBeUndefined();
    await Promise.all([check, vi.runAllTimersAsync()]);
    expect(Date.now() - startMs).toBeGreaterThan(12_000);
    expect(Date.now() - startMs).toBeLessThanOrEqual(30_000);
  });

  it.each([
    [BEAT.tenth, BEAT.tenth],
    [BEAT.tenthPadded, BEAT.tenth],
    [BEAT.later, BEAT.tenth],
    [BEAT.tenth, INVALID_BEAT],
    [INVALID_BEAT, BEAT.later],
  ])("should refuse a stalled, backward or invalid heartbeat from %s to %s within 30s", async (first, second) => {
    const startMs = Date.now();
    io.get.mockResolvedValueOnce(observation(first)).mockResolvedValue(observation(second));
    const check = expect(probeRunnerHeartbeatAdvances()).rejects.toMatchObject({
      name: "ReleasePreflightError",
      message: expect.stringContaining(`${STALLED_DIAGNOSIS} within 30s`),
    });
    await Promise.all([check, vi.runAllTimersAsync()]);
    expect(Date.now() - startMs).toBe(30_000);
    expect(io.get.mock.calls.length).toBeGreaterThan(2);
  });

  it("should fail immediately when the runner goes offline mid-wait", async () => {
    io.get
      .mockResolvedValueOnce(observation(BEAT.whole, "online"))
      .mockResolvedValueOnce(observation(BEAT.whole, "online"))
      .mockResolvedValueOnce(observation(BEAT.whole, "offline"));
    const check = expect(probeRunnerHeartbeatAdvances()).rejects.toMatchObject({
      name: "ReleasePreflightError",
      message: expect.stringContaining(OFFLINE_DIAGNOSIS),
    });
    await Promise.all([check, vi.runAllTimersAsync()]);
    expect(io.get).toHaveBeenCalledTimes(3);
  });

  it("should fail immediately when the runner disappears mid-wait", async () => {
    io.get
      .mockResolvedValueOnce(observation(BEAT.whole, "online"))
      .mockResolvedValueOnce(observation(BEAT.whole, "online"))
      .mockResolvedValueOnce({ items: [] });
    const check = expect(probeRunnerHeartbeatAdvances()).rejects.toMatchObject({
      name: "ReleasePreflightError",
      message: expect.stringContaining(OFFLINE_DIAGNOSIS),
    });
    await Promise.all([check, vi.runAllTimersAsync()]);
    expect(io.get).toHaveBeenCalledTimes(3);
  });
});
