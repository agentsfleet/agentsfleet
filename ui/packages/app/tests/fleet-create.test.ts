import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { awaitFirstTurnSettled } from "./e2e/acceptance/fixtures/fleet-create";
import { TURN_STATUS } from "./e2e/acceptance/fixtures/execution";
import { FLEET_ID, TURN_ID, WORKSPACE } from "./helpers/fleet-fixtures";

const read = vi.fn<typeof fetch>();
const waitForTurn = () => awaitFirstTurnSettled({sessionJwt: crypto.randomUUID()}, WORKSPACE, FLEET_ID, TURN_ID);
const PAST_DEADLINE_MS = 180_001;
const missing = () => Response.json({error_code: "UZ-AGT-015"}, {status: 404});

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubEnv("NEXT_PUBLIC_API_URL", "https://api.example.test");
  vi.stubGlobal("fetch", read.mockReset());
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

it("waits for the runner to open the accepted turn and then for it to settle", async () => {
  read.mockResolvedValueOnce(missing())
    .mockResolvedValueOnce(Response.json({status: TURN_STATUS.received}))
    .mockResolvedValueOnce(Response.json({status: TURN_STATUS.processed}));
  const done = expect(waitForTurn()).resolves.toBeUndefined();
  await Promise.all([done, vi.runAllTimersAsync()]);
  const path = `https://api.example.test/v1/workspaces/${WORKSPACE}/fleets/${FLEET_ID}/turns/${TURN_ID}`;
  expect(read.mock.calls.map(([url]) => url)).toEqual([path, path, path]);
});

it("fails if a previously visible turn disappears", async () => {
  read.mockResolvedValueOnce(Response.json({status: TURN_STATUS.received})).mockResolvedValueOnce(missing());
  const done = expect(waitForTurn()).rejects.toMatchObject({name: "FixtureHttpError", status: 404, code: "UZ-AGT-015"});
  await Promise.all([done, vi.runAllTimersAsync()]);
  expect(read).toHaveBeenCalledTimes(2);
});

it.each([[404, "UZ-AGT-006"], [503, "UZ-AGT-015"]] as const)("surfaces HTTP %i with %s at the first read", async (status, code) => {
  read.mockResolvedValueOnce(Response.json({error_code: code}, {status}));
  await expect(waitForTurn()).rejects.toMatchObject({name: "FixtureHttpError", status, code});
  expect(read).toHaveBeenCalledOnce();
});

it("reports the last missing turn response if the runner never opens it", async () => {
  read.mockResolvedValueOnce(missing()).mockImplementationOnce(async () => {
    vi.setSystemTime(Date.now() + PAST_DEADLINE_MS);
    return Response.json({error_code: "UZ-AGT-015", request_id: "last-read"}, {status: 404});
  });
  const done = expect(waitForTurn()).rejects.toMatchObject({status: 404, code: "UZ-AGT-015", message: expect.stringContaining("last-read")});
  await Promise.all([done, vi.runAllTimersAsync()]);
  expect(read).toHaveBeenCalledTimes(2);
});

it("preserves the transport error when the turn cannot be read", async () => {
  const failure = new TypeError("connection closed");
  read.mockRejectedValueOnce(failure);
  await expect(waitForTurn()).rejects.toBe(failure);
  expect(read).toHaveBeenCalledOnce();
});

it("identifies a visible turn still waiting when the deadline passes", async () => {
  read.mockImplementationOnce(async () => {
    vi.setSystemTime(Date.now() + PAST_DEADLINE_MS);
    return Response.json({status: TURN_STATUS.received});
  });
  await expect(waitForTurn()).rejects.toThrow("first turn never settled; last status received");
  expect(read).toHaveBeenCalledOnce();
});

it.each(["", "unexpected"])("rejects an invalid first-turn status %j", async (status) => {
  read.mockResolvedValueOnce(Response.json({status}));
  await expect(waitForTurn()).rejects.toMatchObject({name: "ZodError"});
  expect(read).toHaveBeenCalledOnce();
});
