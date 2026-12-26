import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row } from "@/tests/helpers/fleet-stream-registry-fixtures";
import { HTTP_STATUS_UNAUTHORIZED } from "@/lib/api/errors";
import { ERROR_CODE } from "@/lib/errors";
import { readTurnDetailRoute } from "./fleet-stream-detail-reader";

// The chat's detail read rides a same-origin GET, never a Server Action, so a
// send in flight cannot hold it up. These pin the request it makes and the
// result shape the registry settles rows from.

const WS = "ws_1";
const FLEET = "fleet_1";
const TURN = "1790573387481-566";
const PROCESSED = "processed";
const DETAIL_URL = `/live/v1/workspaces/${WS}/fleets/${FLEET}/turns/${TURN}`;
const SAVED = row({ turn_id: TURN, status: PROCESSED, response_text: "Done." });
const HTTP_NOT_FOUND = 404;
const OWNER = new AbortController().signal;

const fetchSpy = vi.fn<typeof fetch>();

beforeEach(() => {
  vi.stubGlobal("fetch", fetchSpy);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  fetchSpy.mockReset();
});

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

describe("readTurnDetailRoute", () => {
  it("reads the turn's saved row from the same-origin route, under its owner's signal", async () => {
    fetchSpy.mockResolvedValueOnce(json(SAVED));
    await expect(readTurnDetailRoute(WS, FLEET, TURN, OWNER)).resolves.toEqual({ ok: true, data: SAVED });
    const [url, init] = fetchSpy.mock.calls[0] ?? [];
    expect(url).toBe(DETAIL_URL);
    expect(init?.signal).toBe(OWNER);
  });

  it("encodes every path segment", async () => {
    fetchSpy.mockResolvedValueOnce(json(SAVED));
    await readTurnDetailRoute("ws/1", "fleet 1", "evt?x", OWNER);
    expect(fetchSpy.mock.calls[0]?.[0]).toBe("/live/v1/workspaces/ws%2F1/fleets/fleet%201/turns/evt%3Fx");
  });

  it("reports the route's status on a refusal, so a stale session or a missing turn backs off", async () => {
    fetchSpy.mockResolvedValueOnce(json({ error: "not found" }, HTTP_NOT_FOUND));
    await expect(readTurnDetailRoute(WS, FLEET, TURN, OWNER)).resolves.toMatchObject({ ok: false, status: HTTP_NOT_FOUND });
  });

  it("reads a signed-out redirect as a 401, never following it to the sign-in page", async () => {
    // A fetch under `redirect: "manual"` answers a redirect as an opaque one.
    const redirected = new Response(null, { status: 200 });
    Object.defineProperty(redirected, "type", { value: "opaqueredirect" });
    fetchSpy.mockResolvedValueOnce(redirected);
    await expect(readTurnDetailRoute(WS, FLEET, TURN, OWNER)).resolves.toMatchObject({
      ok: false,
      status: HTTP_STATUS_UNAUTHORIZED,
      errorCode: ERROR_CODE.AUTH_401,
    });
    expect(fetchSpy.mock.calls[0]?.[1]?.redirect).toBe("manual");
  });

  it("refuses a body that is not a row", async () => {
    for (const body of [null, "text", { status: PROCESSED }, { turn_id: TURN }, { turn_id: 7, status: PROCESSED }]) {
      fetchSpy.mockResolvedValueOnce(json(body));
      const result = await readTurnDetailRoute(WS, FLEET, TURN, OWNER);
      expect(result).toMatchObject({ ok: false });
      expect(result).not.toHaveProperty("status");
    }
  });

  it("fails without a status when the connection drops", async () => {
    fetchSpy.mockRejectedValueOnce(new TypeError("Failed to fetch"));
    await expect(readTurnDetailRoute(WS, FLEET, TURN, OWNER)).resolves.toEqual({ ok: false, error: "TypeError: Failed to fetch" });
  });

  it("waits for a slow reply with no clock of its own, and settles it when it arrives", async () => {
    vi.useFakeTimers();
    const slow = Promise.withResolvers<Response>();
    fetchSpy.mockReturnValueOnce(slow.promise);
    const pending = readTurnDetailRoute(WS, FLEET, TURN, OWNER);
    expect(vi.getTimerCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(120_000);
    slow.resolve(json(SAVED));
    await expect(pending).resolves.toEqual({ ok: true, data: SAVED });
  });

  it("cancels a reconciliation read when its owner leaves the conversation", async () => {
    const owner = new AbortController();
    fetchSpy.mockImplementationOnce((_url, init) => new Promise((_resolve, reject) => {
      init?.signal?.addEventListener("abort", () => reject(init.signal?.reason));
    }));
    const pending = readTurnDetailRoute(WS, FLEET, TURN, owner.signal);
    owner.abort();
    expect(fetchSpy.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
    await expect(pending).resolves.toMatchObject({ok: false});
  });
});
