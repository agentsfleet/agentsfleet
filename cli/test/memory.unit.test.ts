// Direct Effect-layer tests for the memory read verbs: the ValidationError
// guards the parser normally pre-empts, table render order, JSON-mode
// selection, workspace resolution, and the ServerError suggestion remap.
// Pure render-helper tests live in memory-render.unit.test.ts (file cap).

import { describe, test, expect } from "bun:test";
import { Effect, Exit, Layer } from "effect";

import {
  memoryListEffectFromFlags,
  memorySearchEffectFromArgs,
} from "../src/commands/memory/memory.ts";
import { Workspaces } from "../src/services/workspaces.ts";
import {
  ConfigError,
  NetworkError,
  ServerError,
  ValidationError,
} from "../src/errors/index.ts";
import {
  failureOf,
  httpLayerFailing,
  httpLayerReturning,
  newCapture,
  runWith,
} from "./helpers-memory-layers.ts";

const FLEET_ID = "01900000-0000-7000-8000-0000005e4e72";
const OTHER_WS_ID = "01900000-0000-7000-8000-0000005e4e73";

// The wire shape: numeric epoch milliseconds (schema/013 BIGINT).
const FIXTURE_ITEMS = [
  { key: "acme_contact", content: "ops@acme.test is the escalation contact", category: "core", updated_at: "2025-12-12T00:45:00Z" },
  { key: "deploy_window", content: "deploys freeze on fridays", category: "daily", updated_at: "2025-12-12T00:43:20Z" },
  { key: "greeting_style", content: "terse, no emoji", category: "conversation", updated_at: "2025-12-12T00:41:40Z" },
];

const FIXTURE_ENVELOPE = {
  items: FIXTURE_ITEMS,
  total: FIXTURE_ITEMS.length,
  next_cursor: null,
};

describe("memory — ValidationError guards", () => {
  test("list fails with ValidationError when --fleet is missing", async () => {
    const cap = newCapture();
    const exit = await runWith(
      memoryListEffectFromFlags({}),
      { http: httpLayerFailing(new NetworkError({ detail: "unused", suggestion: "unused", url: "unused" })), cap },
    );
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.detail).toMatch(/--fleet <id> is required/);
      expect(err.suggestion).toMatch(/agentsfleet fleet memory list/);
    }
  });

  test("search fails with ValidationError when --fleet is missing", async () => {
    const cap = newCapture();
    const exit = await runWith(
      memorySearchEffectFromArgs("acme", {}),
      { http: httpLayerFailing(new NetworkError({ detail: "unused", suggestion: "unused", url: "unused" })), cap },
    );
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.suggestion).toMatch(/agentsfleet fleet memory search/);
    }
  });

  test("search fails with ValidationError when the query is empty", async () => {
    const cap = newCapture();
    const exit = await runWith(
      memorySearchEffectFromArgs("  ", { fleetId: FLEET_ID }),
      { http: httpLayerFailing(new NetworkError({ detail: "unused", suggestion: "unused", url: "unused" })), cap },
    );
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) {
      expect(err.detail).toMatch(/search query is required/);
    }
  });
});

describe("test_memory_list_accepts_starting_after", () => {
  test("--starting-after and --limit both reach the request", async () => {
    const cap = newCapture();
    const paths: string[] = [];
    const exit = await runWith(
      memoryListEffectFromFlags({
        fleetId: FLEET_ID,
        startingAfter: "1765500100000:greeting_style",
        limit: "5",
      }),
      { http: httpLayerReturning(FIXTURE_ENVELOPE, paths), cap },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    // URLSearchParams percent-encodes the cursor's ':' separator.
    expect(paths[0]).toContain("starting_after=1765500100000%3Agreeting_style");
    expect(paths[0]).toContain("limit=5");
  });
});

describe("memory list — the next-page hint is runnable", () => {
  const NEXT = "1765500100000:greeting_style";
  const MORE_ENVELOPE = { ...FIXTURE_ENVELOPE, next_cursor: NEXT };

  test("a non-null next_cursor prints a hint carrying --fleet and the cursor", async () => {
    const cap = newCapture();
    const exit = await runWith(memoryListEffectFromFlags({ fleetId: FLEET_ID }), {
      http: httpLayerReturning(MORE_ENVELOPE, []),
      cap,
    });
    expect(Exit.isSuccess(exit)).toBe(true);
    const hint = cap.infos.find((line) => line.includes("More available"));
    expect(hint).toBeDefined();
    // The printed line has to run as-is. `memory list` refuses without
    // --fleet, so a hint that names only the cursor walks the operator into a
    // usage error instead of the next page.
    expect(hint).toContain(`agentsfleet fleet memory list --fleet=${FLEET_ID} --starting-after=${NEXT}`);
  });

  test("a search says more matched, and its hint repeats the text and every flag given", async () => {
    const cap = newCapture();
    await runWith(memorySearchEffectFromArgs("  what's terse  ", { fleetId: FLEET_ID, limit: "5", workspaceId: OTHER_WS_ID }), {
      http: httpLayerReturning(MORE_ENVELOPE, []),
      cap,
    });
    expect(cap.infos.find((line) => line.includes("More available"))).toContain(
      `Next: agentsfleet fleet memory search 'what'\\''s terse' --fleet=${FLEET_ID} --limit=5 --workspace=${OTHER_WS_ID} --starting-after=${NEXT}`,
    );
  });

  test("search reads on from the cursor it printed, for the same text", async () => {
    const paths: string[] = [];
    await runWith(memorySearchEffectFromArgs("terse", { fleetId: FLEET_ID, startingAfter: NEXT }), {
      http: httpLayerReturning(FIXTURE_ENVELOPE, paths),
      cap: newCapture(),
    });
    expect(paths[0]).toContain(`query=terse&starting_after=${encodeURIComponent(NEXT)}`);
  });

  test("the last page prints no hint", async () => {
    const cap = newCapture();
    await runWith(memorySearchEffectFromArgs("terse", { fleetId: FLEET_ID }), {
      http: httpLayerReturning({ ...FIXTURE_ENVELOPE, next_cursor: null }, []),
      cap,
    });
    expect(cap.infos.some((line) => line.includes("More available"))).toBe(false);
  });
});

describe("test_memory_list_table_newest_first", () => {
  test("list does not re-sort — row order is the server's", async () => {
    const cap = newCapture();
    const reversed = { ...FIXTURE_ENVELOPE, items: [...FIXTURE_ITEMS].reverse() };
    await runWith(
      memoryListEffectFromFlags({ fleetId: FLEET_ID }),
      { http: httpLayerReturning(reversed, []), cap },
    );
    const rows = cap.tables[0]?.rows ?? [];
    expect(rows.map((r) => r["key"])).toEqual(["greeting_style", "deploy_window", "acme_contact"]);
  });
});

describe("test_memory_search_matches", () => {
  test("padded query is trimmed at the boundary before hitting the wire", async () => {
    const paths: string[] = [];
    await runWith(
      memorySearchEffectFromArgs("  acme  ", { fleetId: FLEET_ID }),
      { http: httpLayerReturning(FIXTURE_ENVELOPE, paths), cap: newCapture() },
    );
    expect(paths[0]).toContain("?query=acme");
    expect(paths[0]).not.toContain("%20");
  });
});

describe("memory — malformed envelope", () => {
  test("a malformed envelope (items not an array) renders as empty instead of crashing", async () => {
    const cap = newCapture();
    const exit = await runWith(
      memoryListEffectFromFlags({ fleetId: FLEET_ID, stdoutIsTty: true }),
      { http: httpLayerReturning({ items: 5, total: 5, next_cursor: null }, []), cap },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.tables).toHaveLength(0);
    expect(cap.infos[0]).toMatch(/no memories stored/i);
  });
});

describe("memory — ServerError suggestion remap", () => {
  const serverError = (code: string): ServerError =>
    new ServerError({
      detail: "fleet not found",
      suggestion: "verify the request payload and retry",
      code,
      status: 404,
      requestId: "req_mem_err",
    });

  test("other server codes keep the transport suggestion untouched", async () => {
    const exit = await runWith(
      memoryListEffectFromFlags({ fleetId: FLEET_ID }),
      { http: httpLayerFailing(serverError("UZ-AUTH-003")), cap: newCapture() },
    );
    const err = failureOf(exit);
    if (err instanceof ServerError) {
      expect(err.suggestion).toBe("verify the request payload and retry");
    } else {
      throw new Error("expected ServerError");
    }
  });
});

describe("memory — workspace resolution", () => {
  test("--workspace override short-circuits the config store entirely", async () => {
    const cap = newCapture();
    const paths: string[] = [];
    const overrideWs = "01900000-0000-7000-8000-0000005e4e99";
    // a die-ing Workspaces layer proves the override never touches disk
    const dieStore = Layer.succeed(Workspaces, {
      load: Effect.die("workspace store must not be read when --workspace is passed"),
      save: () => Effect.die("should not be called"),
    });
    const exit = await runWith(
      memoryListEffectFromFlags({ fleetId: FLEET_ID, workspaceId: overrideWs }),
      { http: httpLayerReturning(FIXTURE_ENVELOPE, paths), cap, workspaces: dieStore },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(paths[0]).toContain(`/v1/workspaces/${overrideWs}/`);
  });

  test("no workspace selected fails with ConfigError and the workspace-use suggestion", async () => {
    const emptyStore = Layer.succeed(Workspaces, {
      load: Effect.succeed({ current_workspace_id: null, items: [] }),
      save: () => Effect.die("should not be called"),
    });
    const exit = await runWith(memoryListEffectFromFlags({ fleetId: FLEET_ID }), {
      http: httpLayerFailing(new NetworkError({ detail: "unused", suggestion: "unused", url: "unused" })),
      cap: newCapture(),
      workspaces: emptyStore,
    });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ConfigError);
    if (err instanceof ConfigError) {
      expect(err.detail).toMatch(/no workspace selected/);
      expect(err.suggestion).toMatch(/workspace use <id>|--workspace <id>/);
    }
  });
});
