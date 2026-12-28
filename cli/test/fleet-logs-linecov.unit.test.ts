// Direct Effect-layer tests for logsEffectFromFlags. Reaches branches that
// the spawned-CLI path never lands: the invalid-id ValidationError inside
// requireFleetId, the cursor query-string append, and the JSON-mode early
// return. Each runs the exported handler against in-memory layers so the
// inner closures fire as callable units.

import { describe, test, expect } from "bun:test";
import { Effect, Exit, Layer, Option } from "effect";

import { logsEffectFromFlags } from "../src/commands/fleet/logs.ts";
import { instantCell } from "../src/output/index.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { wsFleetTurnsPath } from "../src/lib/api-paths.ts";
import { ServerError, ValidationError } from "../src/errors/index.ts";
import {
  configLayer,
  credentialsLayer,
  failureOf,
  newCapture,
  runWith,
  workspacesLayer,
} from "./helpers-memory-layers.ts";

// A real uuidv7 (version nibble = 7) so validateRequiredId returns ok and the
// happy path proceeds; the invalid case below uses a deliberately malformed id.
const VALID_FLEET_ID = "0192a3b4-c5d6-7e8f-9012-345678901234";
const INVALID_FLEET_ID = "not-a-uuid";
const WORKSPACE_ID = "ws_linecov";
const CURSOR_TOKEN = "cur_abc123";
const STORED_TOKEN = "tok_stored";

const dieingHttpLayer = (): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: () => Effect.die("http.request should not be called"),
  });

const runLogs = async (
  flags: Parameters<typeof logsEffectFromFlags>[0],
  opts: { jsonMode?: boolean; response?: unknown; http?: Layer.Layer<HttpClient> } = {},
) => {
  const cap = newCapture();
  const paths: string[] = [];
  const jsonMode = opts.jsonMode ?? false;
  const exit = await runWith(logsEffectFromFlags(flags), {
    jsonMode,
    config: configLayer(jsonMode, { accessToken: Option.none() }),
    credentials: credentialsLayer(STORED_TOKEN),
    workspaces: workspacesLayer(WORKSPACE_ID),
    http: opts.http ?? Layer.succeed(HttpClient, {
      request: (<T>(input: { path: string }) => {
        paths.push(input.path);
        return Effect.succeed((input.path.endsWith("/subagents") ? { items: [], next_cursor: null } : opts.response ?? { items: [] }) as T);
      }) as HttpClient["request"],
    }),
    cap,
  });
  return { exit, cap, paths };
};

test("logs uses an explicit page limit in the request", async () => {
  const { exit, paths } = await runLogs({ fleetId: VALID_FLEET_ID, limit: "41" });
  expect(Exit.isSuccess(exit)).toBe(true);
  expect(paths.at(-1)).toContain("limit=41");
});

describe("logsEffectFromFlags — id validation guard", () => {
  test("fails with ValidationError when fleetId is a malformed (non-uuidv7) id", async () => {
    const { exit, paths } = await runLogs(
      { fleetId: INVALID_FLEET_ID },
      { http: dieingHttpLayer() },
    );
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.detail).toMatch(/invalid fleet_id/i);
      // The suggestion names the fix; asserting it differs from the detail is
      // what keeps the pre-M171 echo from coming back.
      expect(err.suggestion).toMatch(/usage: agentsfleet fleet logs --fleet <id>/);
      expect(err.suggestion).not.toBe(err.detail);
    }
    // Guard fires before any network call.
    expect(paths).toEqual([]);
  });
});

describe("logsEffectFromFlags — JSON mode", () => {
  test("prints the raw response as JSON and returns early without an event stream", async () => {
    const response = {
      items: [{ created_at: "2023-11-14T22:13:20Z", actor: "fleet", status: "done" }],
      next_cursor: "next_xyz",
    };
    const { exit, cap } = await runLogs(
      { fleetId: VALID_FLEET_ID },
      { jsonMode: true, response },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    // printJson received the exact transport payload.
    expect(cap.jsons).toHaveLength(1);
    expect(cap.jsons[0]).toEqual(response);
    // Early return: no human-readable event-stream lines were emitted.
    expect(cap.infos).toHaveLength(0);
  });
});

describe("logsEffectFromFlags — cursor pagination", () => {
  test("appends a non-empty cursor to the events query string", async () => {
    const { exit, paths } = await runLogs({ fleetId: VALID_FLEET_ID, cursor: CURSOR_TOKEN });
    expect(Exit.isSuccess(exit)).toBe(true);
    const base = wsFleetTurnsPath(WORKSPACE_ID, VALID_FLEET_ID);
    const turnsPath = paths.at(-1);
    expect(turnsPath).toStartWith(`${base}?`);
    expect(turnsPath).toContain(`cursor=${CURSOR_TOKEN}`);
    expect(turnsPath).toContain("limit=20");
  });

  test("omits the cursor parameter when no cursor flag is supplied", async () => {
    const { exit, paths } = await runLogs({ fleetId: VALID_FLEET_ID });
    expect(Exit.isSuccess(exit)).toBe(true);
    const turnsPath = paths.at(-1);
    expect(turnsPath).toBeDefined();
    expect(turnsPath).not.toContain("cursor=");
  });
});

const FALLBACK = "—";

describe("instantCell — malformed input never throws", () => {
  test("falls back to the em-dash literal for anything that is not an instant", () => {
    // Truthy-but-unparseable values used to throw `RangeError: Invalid time
    // value`, crashing the whole `logs` command.
    expect(() => instantCell("garbage")).not.toThrow();
    expect(instantCell("garbage")).toBe(FALLBACK);
    expect(instantCell("2025-13-01T00:00:00Z")).toBe(FALLBACK);
    expect(instantCell("2025-01-01")).toBe(FALLBACK);
  });

  test("refuses an epoch-millisecond number", () => {
    expect(instantCell(1735689600000)).toBe(FALLBACK);
    expect(instantCell(Number.NaN)).toBe(FALLBACK);
  });

  test("absent input renders the fallback literal, or the caller's own", () => {
    expect(instantCell(null)).toBe(FALLBACK);
    expect(instantCell(undefined)).toBe(FALLBACK);
    expect(instantCell("")).toBe(FALLBACK);
    expect(instantCell(null, "never")).toBe("never");
  });

  test("an instant renders exactly as the daemon wrote it", () => {
    expect(instantCell("2025-01-01T00:00:00Z")).toBe("2025-01-01T00:00:00Z");
    expect(instantCell("2025-01-01T00:00:00.25Z")).toBe("2025-01-01T00:00:00.25Z");
  });

  test("a malformed created_at does not crash the human-readable event stream", async () => {
    const { exit, cap } = await runLogs(
      { fleetId: VALID_FLEET_ID },
      { response: { items: [{ created_at: "garbage", actor: "fleet", status: "done" }] } },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.infos.some((line) => line.includes(FALLBACK))).toBe(true);
  });
});

describe("logsEffectFromFlags — nothing is left out without a word", () => {
  const FAILED = new ServerError({ code: "UZ-INTERNAL-001", detail: "The database is busy", status: 503, requestId: null, suggestion: "retry" });
  const turn = { created_at: "2025-01-01T00:00:00Z", actor: "fleet", status: "processed" };
  // The subagent read is refused; the turns answer.
  const halfHttp = (response: unknown): Layer.Layer<HttpClient> =>
    Layer.succeed(HttpClient, {
      request: (<T>(input: { path: string }) =>
        input.path.endsWith("/subagents") ? Effect.fail(FAILED) : Effect.succeed(response as T)) as HttpClient["request"],
    });

  test("a reply cut to one line ends in an ellipsis, and a short one is whole", async () => {
    const { cap } = await runLogs({ fleetId: VALID_FLEET_ID }, {
      response: { items: [{ ...turn, response_text: "a".repeat(81) },
        { ...turn, response_text: "Done\nand dusted", effort_fallback: { requested: "xhigh" } }] },
    });
    const text = cap.infos.join("\n");
    expect(text).toMatch(/ a+…$/m);
    expect(text).toContain("  Done and dusted");
    expect(text).toContain("Extra high is unavailable. Used model default.");
  });

  test("the next-page command runs as it is printed", async () => {
    const response = { items: [turn], next_cursor: CURSOR_TOKEN };
    const plain = await runLogs({ fleetId: VALID_FLEET_ID }, { response });
    expect(plain.cap.infos.join("\n")).toContain(`More: agentsfleet fleet logs --fleet=${VALID_FLEET_ID} --cursor=${CURSOR_TOKEN}`);
    const sized = await runLogs({ fleetId: VALID_FLEET_ID, limit: "5" }, { response });
    expect(sized.cap.infos.join("\n")).toContain(`--fleet=${VALID_FLEET_ID} --limit=5 --cursor=${CURSOR_TOKEN}`);
  });

  test("a failed subagent read is said beside the turns, on a terminal and in JSON", async () => {
    const response = { items: [turn], next_cursor: null };
    const shown = await runLogs({ fleetId: VALID_FLEET_ID }, { http: halfHttp(response) });
    expect(Exit.isSuccess(shown.exit)).toBe(true);
    expect(shown.cap.stderr).toEqual(["warn: Subagents could not be read: The database is busy"]);
    expect(shown.cap.infos.join("\n")).toContain("processed");
    const json = await runLogs({ fleetId: VALID_FLEET_ID }, { jsonMode: true, http: halfHttp(response) });
    expect(json.cap.jsons[0]).toEqual({ ...response, subagents_error: { code: "UZ-INTERNAL-001", message: "The database is busy" } });
  });
});
