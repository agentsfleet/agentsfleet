// Integration tests for fleet.ts status / archive / delete handlers. Each test exercises one CLI invocation against a mock API server
// and asserts the exit code, output text, and API calls recorded.

import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { bufferStream, withAuthedStateDir, cliEnv } from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";
import { FLEET } from "./helpers-fleet.ts";
import { AGENTSFLEET_STATUS } from "../src/constants/fleet-status.ts";
import { FLEET_LIST_INVALID, FLEET_RESPONSE_INVALID } from "../src/commands/fleet/read.ts";

const WS_ID = "01900000-0000-7000-8000-000000b00b00";
const FLEET_ID = "01900000-0000-7000-8000-000000c0ffee";
const IDLE_ID = "01900000-0000-7000-8000-000000c0ffef";
const CREATE_HINT = 'Start one with: agentsfleet fleet create "<message>"';
const authedScope = <T>(fn: (stateDir: string) => Promise<T>): Promise<T> =>
  withAuthedStateDir({ workspaceId: WS_ID, sessionId: "sess_fleet_test" }, fn);

function errorEnvelope(code: string, message: string, requestId = "req_fleet_test") {
  return { error_code: code, detail: message, request_id: requestId };
}

// ---------------------------------------------------------------------------
// status (top-level `status` command)
// ---------------------------------------------------------------------------

describe("status", () => {
  test("renders the daemon's decimal-string counters without losing digits", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/workspaces/${WS_ID}/fleets`]: () =>
          jsonResponse(200, {
            items: [{ id: FLEET_ID, name: "big-bot", status: "active", events_processed: "9007199254740993", budget_used_nanos: "9223372036854775807" }],
          }),
      };
      await withMockApi(routes, async (apiUrl) => {
        const out = bufferStream();
        const code = await runCli(
          ["fleet", "status"],
          { stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).toBe(0);
        const text = out.read();
        expect(text).toContain("9007199254740993");
        expect(text).toContain("$9,223,372,036.8548");
      });
    });
  });

  test("populated list prints name, status, events, and budget columns", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/workspaces/${WS_ID}/fleets`]: () =>
          jsonResponse(200, {
            items: [
              { id: FLEET_ID, name: "my-bot", status: "active", events_processed: "42", budget_used_nanos: "1230000000" },
              { id: IDLE_ID, name: "idle-bot", status: "archived", events_processed: "0", budget_used_nanos: "0" },
            ],
          }),
      };
      await withMockApi(routes, async (apiUrl, calls) => {
        const out = bufferStream();
        const code = await runCli(
          ["fleet", "status"],
          { stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).toBe(0);
        const text = out.read();
        expect(text).toContain("my-bot");
        expect(text).toContain("$1.23");
        expect(text).toContain("idle-bot");
        expect(text).toContain("$0.00");
        // `status` also reads the approvals inbox: the Fleet list carries no
        // pending count, so a Waiting column sourced from the row would print
        // 0 for a parked Fleet.
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([
          `GET /v1/workspaces/${WS_ID}/fleets`,
          `GET /v1/workspaces/${WS_ID}/approvals`,
        ]);
      });
    });
  });

  test("empty items array prints the no-fleets hint", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/workspaces/${WS_ID}/fleets`]: () => jsonResponse(200, { items: [] }),
      };
      await withMockApi(routes, async (apiUrl) => {
        const out = bufferStream();
        const code = await runCli(
          ["fleet", "status"],
          { stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).toBe(0);
        const output = out.read();
        expect(output).toContain("No fleets running");
        expect(output).toContain(CREATE_HINT);
        expect(output).not.toContain("install");
      });
    });
  });

  // The daemon always sends `items` and both counters as decimal strings. A body
  // that does not is refused by name before any row renders: `BigInt("12.5")`
  // used to throw a bare SyntaxError out of the table instead.
  test.each([
    ["a non-integer counter", { items: [{ id: FLEET_ID, name: "my-bot", status: "active", events_processed: "1", budget_used_nanos: "12.5" }] }],
    ["an oversized monetary counter", { items: [{ id: FLEET_ID, name: "my-bot", status: "active", events_processed: "1", budget_used_nanos: "9223372036854775808" }] }],
    ["a missing counter", { items: [{ id: FLEET_ID, name: "my-bot", status: "active", events_processed: "1" }] }],
    ["a row without an identifier", { items: [{ name: "my-bot", status: "active", events_processed: "0", budget_used_nanos: "0" }] }],
    ["a body without items", {}],
  ])("%s is refused as FLEET_LIST_INVALID without a stack", async (_label, body) => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/workspaces/${WS_ID}/fleets`]: () => jsonResponse(200, body),
      };
      await withMockApi(routes, async (apiUrl, calls) => {
        const out = bufferStream();
        const err = bufferStream();
        const code = await runCli(
          ["fleet", "status"],
          { stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).not.toBe(0);
        const text = `${out.read()}\n${err.read()}`;
        expect(text).toContain(FLEET_LIST_INVALID);
        expect(text).not.toContain("SyntaxError");
        expect(text).not.toMatch(/^\s+at /mu);
        expect(text).not.toContain("my-bot");
        // Refused before the approvals inbox is read: nothing renders.
        expect(calls.map((c) => c.path)).toEqual([`/v1/workspaces/${WS_ID}/fleets`]);
      });
    });
  });

  test("--json emits the raw API JSON envelope", async () => {
    await authedScope(async () => {
      const payload = {
        items: [{ id: FLEET_ID, name: "bot-a", status: "active", events_processed: "7", budget_used_nanos: "0", created_at: "1970-01-01T00:00:00.001Z" }],
        total: null, next_cursor: null,
      };
      const routes: MockRoutes = {
        [`GET /v1/workspaces/${WS_ID}/fleets`]: () => jsonResponse(200, payload),
      };
      await withMockApi(routes, async (apiUrl) => {
        const out = bufferStream();
        const code = await runCli(
          ["fleet", "status", "--json"],
          { stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).toBe(0);
        // The validated body is printed as the daemon sent it, keys the
        // decoder does not read included.
        expect(JSON.parse(out.read())).toMatchObject(payload);
      });
    });
  });

  test("reads every page, as text and as JSON", async () => {
    const row = (id: string, name: string) => ({ id, name, status: "active", events_processed: "1", budget_used_nanos: "0", created_at: "2026-11-01T00:00:00Z", note: name });
    const pages = new Map<string | null, object>([[null, { items: [row(FLEET_ID, "first-page")], next_cursor: "a" }],
      ["a", { items: [row(IDLE_ID, "second-page")], next_cursor: "b" }], ["b", { items: [row(FLEET_ID, "last-page")], next_cursor: null }]]);
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/workspaces/${WS_ID}/fleets`]: (_req, url) =>
          jsonResponse(200, { ...pages.get(url.searchParams.get("starting_after")), total: null }),
      };
      await withMockApi(routes, async (apiUrl, calls) => {
        const run = async (args: string[]) => {
          const out = bufferStream();
          const code = await runCli(["fleet", "status", ...args], { stdout: out.stream, stderr: bufferStream().stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) });
          expect(code).toBe(0);
          return out.read();
        };
        const text = await run([]);
        for (const name of ["first-page", "second-page", "last-page"]) expect(text).toContain(name);
        expect(calls.filter((call) => call.path.endsWith("/fleets")).map((call) => call.search)).toEqual(["", "?starting_after=a", "?starting_after=b"]);
        const body = JSON.parse(await run(["--json"])) as { items: Array<{ note: string }>; next_cursor: null; total: null };
        expect(body.items.map((item) => item.note)).toEqual(["first-page", "second-page", "last-page"]);
        expect(body).toMatchObject({ next_cursor: null, total: null });
      });
    });
  });

  test("a cursor the server repeats fails the read instead of looping", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = { [`GET /v1/workspaces/${WS_ID}/fleets`]: () => jsonResponse(200, { items: [], next_cursor: "a" }) };
      await withMockApi(routes, async (apiUrl, calls) => {
        const err = bufferStream();
        const code = await runCli(["fleet", "status"], { stdout: bufferStream().stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) });
        expect(code).not.toBe(0);
        expect(err.read()).toContain("FLEET_LIST_CURSOR_REPEATED");
        expect(calls).toHaveLength(2);
      });
    });
  });

  test("API 5xx surfaces error code and exits non-zero", async () => {
    await authedScope(async () => {
      const routes: MockRoutes = {
        [`GET /v1/workspaces/${WS_ID}/fleets`]: () =>
          jsonResponse(503, errorEnvelope("UZ-INTERNAL-001", "Database unavailable")),
      };
      await withMockApi(routes, async (apiUrl) => {
        const err = bufferStream();
        const code = await runCli(
          ["fleet", "status"],
          { stdout: bufferStream().stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }) },
        );
        expect(code).not.toBe(0);
        expect(err.read()).toContain("UZ-INTERNAL-001");
      });
    });
  });

});

// ---------------------------------------------------------------------------
// archive / delete — each reads the fleet for its current
// resource tag, then mutates under If-Match (public/openapi.json: patch_fleet
// and delete_fleet both require the header).
// ---------------------------------------------------------------------------

const FLEET_PATH = `/v1/workspaces/${WS_ID}/fleets/${FLEET_ID}`;
const FLEET_ETAG = FLEET.etag;
const fleetWith = (status: string) => ({ ...FLEET, id: FLEET_ID, status });

const run = (apiUrl: string, argv: ReadonlyArray<string>) => {
  const out = bufferStream();
  const err = bufferStream();
  return runCli([...argv], {
    stdout: out.stream, stderr: err.stream, env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
  }).then((code) => ({ code, out: out.read(), err: err.read() }));
};

const LIFECYCLE = [
  ["archive", AGENTSFLEET_STATUS.ARCHIVED, "archived"],
] as const;

for (const [verb, target, pastTense] of LIFECYCLE) {
  describe(verb, () => {
    const routes = (patch: MockRoutes[string]): MockRoutes => ({
      [`GET ${FLEET_PATH}`]: () => jsonResponse(200, fleetWith(AGENTSFLEET_STATUS.ACTIVE)),
      [`PATCH ${FLEET_PATH}`]: patch,
    });

    test(`PATCHes status=${target} under the observed tag and prints confirmation`, async () => {
      await authedScope(async () => {
        await withMockApi(routes(() => jsonResponse(200, fleetWith(target))), async (apiUrl, calls) => {
          const result = await run(apiUrl, ["fleet", verb, FLEET_ID]);
          expect(result.code).toBe(0);
          expect(result.out).toContain(pastTense);
          expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([`GET ${FLEET_PATH}`, `PATCH ${FLEET_PATH}`]);
          const patch = calls[1];
          expect(patch?.headers["if-match"]).toBe(FLEET_ETAG);
          expect(JSON.parse(patch?.body ?? "{}")).toEqual({ status: target });
        });
      });
    });

    test("--json emits the PATCH response as JSON", async () => {
      await authedScope(async () => {
        await withMockApi(routes(() => jsonResponse(200, fleetWith(target))), async (apiUrl) => {
          const result = await run(apiUrl, ["fleet", verb, FLEET_ID, "--json"]);
          expect(result.code).toBe(0);
          expect((JSON.parse(result.out) as { status?: string }).status).toBe(target);
        });
      });
    });

    test("API 4xx exits non-zero and surfaces the error code", async () => {
      await authedScope(async () => {
        const refusal = () => jsonResponse(409, errorEnvelope("UZ-AGT-009", "Fleet tag is stale"));
        await withMockApi(routes(refusal), async (apiUrl) => {
          const result = await run(apiUrl, ["fleet", verb, FLEET_ID]);
          expect(result.code).not.toBe(0);
          expect(result.err).toContain("UZ-AGT-009");
          expect(result.out).not.toContain(pastTense);
        });
      });
    });
  });
}

test("a fleet read that does not match the API shape refuses before any mutation", async () => {
  await authedScope(async () => {
    const routes: MockRoutes = {
      [`GET ${FLEET_PATH}`]: () => jsonResponse(200, { fleet_id: FLEET_ID, status: "active" }),
    };
    await withMockApi(routes, async (apiUrl, calls) => {
      const result = await run(apiUrl, ["fleet", "archive", FLEET_ID]);
      expect(result.code).not.toBe(0);
      expect(result.err).toContain(FLEET_RESPONSE_INVALID);
      expect(calls.map((c) => c.method)).toEqual(["GET"]);
    });
  });
});

describe("delete", () => {
  const routes = (remove: MockRoutes[string]): MockRoutes => ({
    [`GET ${FLEET_PATH}`]: () => jsonResponse(200, fleetWith(AGENTSFLEET_STATUS.ACTIVE)),
    [`DELETE ${FLEET_PATH}`]: remove,
  });
  const gone = () => new Response(null, { status: 204 });

  test("DELETEs the fleet under the observed tag and prints confirmation", async () => {
    await authedScope(async () => {
      await withMockApi(routes(gone), async (apiUrl, calls) => {
        const result = await run(apiUrl, ["fleet", "delete", FLEET_ID]);
        expect(result.code).toBe(0);
        expect(result.out).toContain("deleted");
        expect(calls.map((c) => `${c.method} ${c.path}`)).toEqual([`GET ${FLEET_PATH}`, `DELETE ${FLEET_PATH}`]);
        expect(calls[1]?.headers["if-match"]).toBe(FLEET_ETAG);
      });
    });
  });

  test("--json prints JSON with fleet_id and deleted:true", async () => {
    await authedScope(async () => {
      await withMockApi(routes(gone), async (apiUrl) => {
        const result = await run(apiUrl, ["fleet", "delete", FLEET_ID, "--json"]);
        expect(result.code).toBe(0);
        const parsed = JSON.parse(result.out) as { fleet_id?: string; deleted?: boolean };
        expect(parsed.fleet_id).toBe(FLEET_ID);
        expect(parsed.deleted).toBe(true);
      });
    });
  });

  test("API 4xx exits non-zero and surfaces the error code", async () => {
    await authedScope(async () => {
      const refusal = () => jsonResponse(412, errorEnvelope("UZ-FLEET-002", "The fleet changed; read it again"));
      await withMockApi(routes(refusal), async (apiUrl) => {
        const result = await run(apiUrl, ["fleet", "delete", FLEET_ID]);
        expect(result.code).not.toBe(0);
        expect(result.err).toContain("UZ-FLEET-002");
        expect(result.out).not.toContain("deleted");
      });
    });
  });
});
