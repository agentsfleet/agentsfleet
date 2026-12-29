// `agentsfleet fleet status` answered for the whole workspace and there was no way
// to ask about one fleet. `status` keeps that meaning — narrowing it would
// change a shipped command for every caller — and the one-fleet read is
// `fleet show <fleet_id>`, named the way every other single-resource read on
// this surface is named.

import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { bufferStream, withAuthedStateDir, cliEnv } from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";
import { FLEET_LIST_INVALID } from "../src/commands/fleet/read.ts";

const WS_ID = "01900000-0000-7000-8000-00000067e210";
const WANTED = "01900000-0000-7000-8000-0000000f1ee7";
const OTHER = "01900000-0000-7000-8000-0000000f1ee8";
const UNROUTABLE = "http://127.0.0.1:9/";
const FLEET_ROW = {
  id: WANTED, name: "reviewer", status: "active", events_processed: "7",
  budget_used_nanos: "9223372036854775807", definition: { description: "Review incoming changes" },
};
const DETAIL_ROUTE = `GET /v1/workspaces/${WS_ID}/fleets/${WANTED}`;

const routes: MockRoutes = {
  [`GET /v1/workspaces/${WS_ID}/fleets`]: () =>
    jsonResponse(200, {
      items: [
        { id: WANTED, name: "reviewer", status: "active", events_processed: "0", budget_used_nanos: "0" },
        { id: OTHER, name: "responder", status: "archived", events_processed: "0", budget_used_nanos: "0" },
      ],
    }),
  [DETAIL_ROUTE]: () => jsonResponse(200, FLEET_ROW),
  [`GET /v1/workspaces/${WS_ID}/approvals`]: () => jsonResponse(200, { items: [] }),
};

const run = async (argv: ReadonlyArray<string>, apiOverride?: string, overrides: MockRoutes = {}) => {
  let text = "";
  let code = -1;
  let recordedCalls: ReadonlyArray<{ method: string; path: string; search: string }> = [];
  await withAuthedStateDir({ workspaceId: WS_ID }, async () => {
    await withMockApi({ ...routes, ...overrides }, async (apiUrl, calls) => {
      const out = bufferStream();
      const err = bufferStream();
      code = await runCli([...argv], {
        stdout: out.stream,
        stderr: err.stream,
        env: cliEnv({ AGENTSFLEET_API_URL: apiOverride ?? apiUrl }),
      });
      text = `${out.read()}\n${err.read()}`;
      recordedCalls = calls.map(({ method, path, search }) => ({ method, path, search }));
    });
  });
  return { code, text, calls: recordedCalls };
};

describe("one fleet has a one-fleet command", () => {
  test("fleet show reports that fleet and no other", async () => {
    const { code, text } = await run(["fleet", "show", WANTED]);
    expect(code).toBe(0);
    expect(text).toContain("reviewer");
    expect(text).not.toContain("responder");
    expect(text).toContain("$9,223,372,036.8548");
  });

  test.each([undefined, 42, "9223372036854775808"])("rejects a malformed detail amount before text or JSON success: %j", async (amount) => {
    for (const format of [[], ["--json"]]) {
      const { code, text } = await run(["fleet", "show", WANTED, ...format], undefined, {
        [DETAIL_ROUTE]: () => jsonResponse(200, { ...FLEET_ROW, budget_used_nanos: amount }),
      });
      expect(code).not.toBe(0);
      expect(text).toContain(FLEET_LIST_INVALID);
      expect(text).not.toContain("$0.00");
      expect(text).not.toContain('"success":true');
    }
  });

  test("JSON preserves the full served detail beyond the fields the text view consumes", async () => {
    const { code, text } = await run(["fleet", "show", WANTED, "--json"]);
    expect(code).toBe(0);
    expect(JSON.parse(text).items).toEqual([FLEET_ROW]);
  });

  test("status still reports every fleet in the workspace, and takes no identifier", async () => {
    const { code, text } = await run(["fleet", "status"]);
    expect(code).toBe(0);
    expect(text).toContain("reviewer");
    expect(text).toContain("responder");
  });

  test("fleet show refuses a malformed identifier before a request is issued", async () => {
    // The unroutable API proves the refusal is client-side: a dial would
    // surface as a connection error rather than INVALID_ARGUMENT.
    const { code, text } = await run(["fleet", "show", "not-a-uuid", "--json"], UNROUTABLE);
    expect(code).not.toBe(0);
    expect(text).toContain("INVALID_ARGUMENT");
    expect(text).not.toContain("ECONNREFUSED");
  });

  test("fleet show reads pending_approvals from the detail payload without walking /approvals", async () => {
    const parked = await run(["fleet", "show", WANTED], undefined, {
      [DETAIL_ROUTE]: () => jsonResponse(200, { ...FLEET_ROW, pending_approvals: 2, reasoning_effort: "medium" }),
    });
    expect(parked.code).toBe(0);
    expect(parked.text).toMatch(/Waiting\s+·\s+2/);
    expect(parked.text).toContain("Requested effort · Medium");
    expect(parked.text).toContain("agentsfleet fleet approvals list");
    expect(parked.calls.map((c) => `${c.method} ${c.path}`)).toEqual([DETAIL_ROUTE]);

    const clear = await run(["fleet", "show", WANTED], undefined, {
      [DETAIL_ROUTE]: () => jsonResponse(200, { ...FLEET_ROW, pending_approvals: 0 }),
    });
    expect(clear.code).toBe(0);
    expect(clear.text).toMatch(/Waiting\s+·\s+0/);
    expect(clear.text).toContain("Requested effort · Model default");
    expect(clear.text).not.toContain("Some fleets are waiting on approval");
    expect(clear.calls.map((c) => `${c.method} ${c.path}`)).toEqual([DETAIL_ROUTE]);
  });

  test("fleet show falls back to /approvals when the detail payload omits pending_approvals", async () => {
    const { code, text, calls } = await run(["fleet", "show", WANTED], undefined, {
      [`GET /v1/workspaces/${WS_ID}/approvals`]: () =>
        jsonResponse(200, { items: [{ gate_id: "g-1", fleet_id: WANTED, status: "pending" }] }),
    });
    expect(code).toBe(0);
    expect(text).toMatch(/Waiting\s+·\s+1/);
    expect(calls.some((c) => c.path.endsWith("/approvals"))).toBe(true);
  });

  test.each([-1, 1.5, "2"])("rejects malformed pending_approvals on detail payload: %j", async (pending) => {
    const { code, text } = await run(["fleet", "show", WANTED], undefined, {
      [DETAIL_ROUTE]: () => jsonResponse(200, { ...FLEET_ROW, pending_approvals: pending }),
    });
    expect(code).not.toBe(0);
    expect(text).toContain(FLEET_LIST_INVALID);
  });

  test("status takes no identifier at all — the workspace view is its whole job", async () => {
    const { code, text } = await run(["fleet", "status", WANTED]);
    expect(code).not.toBe(0);
    expect(text).toContain("Unexpected positional argument");
  });
});
