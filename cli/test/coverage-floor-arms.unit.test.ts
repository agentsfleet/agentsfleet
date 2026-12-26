// Floor-closure arms — the branches `main` shipped uncovered, pinned the day
// the 100% floor became enforcing (scripts/enforce-coverage.mjs wired into CI).
// Each block names the file it closes; every test drives an exported effect
// through the shared memory layers, never internals.

import { describe, expect, test } from "bun:test";
import { Effect, Exit, Layer } from "effect";

import {
  apiKeyCreateEffectFromArgs,
  apiKeyListEffectFromArgs,
  apiKeyRevokeEffectFromId,
  apiKeyDeleteEffectFromId,
} from "../src/commands/api-key/api-key.ts";
import {
  connectorListEffectFromArgs,
  connectorStatusEffectFromArgs,
} from "../src/commands/connector/connector.ts";
import {
  scheduleListEffectFromArgs,
  scheduleUpdateEffectFromArgs,
} from "../src/commands/schedule/schedule.ts";
import { HttpClient } from "../src/services/http-client.ts";
import { ValidationError } from "../src/errors/index.ts";
import {
  failureOf,
  httpLayerReturning,
  newCapture,
  runWith,
} from "./helpers-memory-layers.ts";

const VALID_ID = "01900000-0000-7000-8000-0000000000aa";
const VALID_ID_2 = "01900000-0000-7000-8000-0000000000bb";

/** Answers per-path so multi-request flows (pagination walks) are drivable. */
const httpLayerByPath = (
  answer: (path: string) => unknown,
  paths: string[],
): Layer.Layer<HttpClient> =>
  Layer.succeed(HttpClient, {
    request: ((input: { path: string }) => {
      paths.push(input.path);
      return Effect.succeed(answer(input.path));
    }) as HttpClient["request"],
  });

// ── src/commands/api-key/api-key.ts ─────────────────────────────────────────────────

describe("api_key floor arms", () => {
  test("JSON mode prints the raw envelope for create, list, revoke, and delete", async () => {
    const cap = newCapture();
    const paths: string[] = [];
    const http = httpLayerReturning({ id: VALID_ID, items: [] }, paths);

    for (const effect of [
      apiKeyCreateEffectFromArgs({ name: "ci-key" }),
      apiKeyListEffectFromArgs({ sort: undefined }),
      apiKeyRevokeEffectFromId(VALID_ID),
      apiKeyDeleteEffectFromId(VALID_ID),
    ]) {
      const exit = await runWith(effect, { cap, http, jsonMode: true });
      expect(Exit.isSuccess(exit)).toBe(true);
    }
    expect(cap.jsons.length).toBe(4);
    expect(cap.infos).toEqual([]);
  });

  test("an empty key list reports itself in human mode instead of a bare table", async () => {
    const cap = newCapture();
    const exit = await runWith(
      apiKeyListEffectFromArgs({ sort: undefined }),
      { cap, http: httpLayerReturning({ items: [] }, []) },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.infos.join("\n")).toContain("no API keys found");
  });

  test.each([
    ["invalid --sort", apiKeyListEffectFromArgs({ sort: "bogus" }), /sort must be/],
    ["blank key id", apiKeyRevokeEffectFromId("   "), /api_key_id/i],
    ["malformed key id", apiKeyDeleteEffectFromId("bad/key id"), /api_key_id/i],
  ])("rejects %s before calling HTTP", async (_label, effect, pattern) => {
    const paths: string[] = [];
    const exit = await runWith(effect, { cap: newCapture(), http: httpLayerReturning({}, paths) });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    if (err instanceof ValidationError) expect(err.detail).toMatch(pattern);
    expect(paths).toEqual([]);
  });
});

// ── src/commands/connector/connector.ts ───────────────────────────────────────────────

describe("connector floor arms", () => {
  const ENTRY = {
    id: "github",
    name: "GitHub",
    configured: true,
    connected: false,
  };

  test("JSON mode prints connector summaries verbatim", async () => {
    const cap = newCapture();
    const exit = await runWith(connectorListEffectFromArgs(undefined), {
      cap,
      http: httpLayerReturning([ENTRY], []),
      jsonMode: true,
    });
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.jsons.length).toBe(1);
  });

  test("an empty catalog reports itself in human mode", async () => {
    const cap = newCapture();
    const exit = await runWith(connectorListEffectFromArgs(undefined), {
      cap,
      http: httpLayerReturning([], []),
    });
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.infos.join("\n")).toContain("no connectors found");
  });

  test("status renders numeric and boolean detail cells through the primitive normalizer", async () => {
    const cap = newCapture();
    const paths: string[] = [];
    const http = httpLayerByPath(
      (path) =>
        path.endsWith("/github")
          ? { status: "connected", installation_id: 42, active: true }
          : [{ id: "github", name: "GitHub", configured: true, connected: true }],
      paths,
    );
    const exit = await runWith(connectorStatusEffectFromArgs(undefined, "github"), { cap, http });
    expect(Exit.isSuccess(exit)).toBe(true);
    // The detail table carries the number and the boolean as rendered cells.
    const cells = JSON.stringify(cap.tables);
    expect(cells).toContain("42");
    expect(cells).toContain("true");
  });

  test("status of a provider absent from the catalog is a typed refusal", async () => {
    const cap = newCapture();
    const exit = await runWith(connectorStatusEffectFromArgs(undefined, "gitlab"), {
      cap,
      http: httpLayerReturning([ENTRY], []),
    });
    const err = failureOf(exit);
    expect(err).toBeInstanceOf(ValidationError);
    expect(err?.detail).toContain("unknown connector provider");
  });
});

// ── src/commands/schedule/schedule.ts ──────────────────────────────────────────

describe("fleet_schedule floor arms", () => {
  test("a malformed fleet id is refused before any request", async () => {
    const cap = newCapture();
    const paths: string[] = [];
    const exit = await runWith(
      scheduleListEffectFromArgs("not-a-uuid", {}),
      { cap, http: httpLayerReturning({ items: [] }, paths) },
    );
    expect(failureOf(exit)?.suggestion).toContain("uuidv7");
    expect(paths).toEqual([]);
  });

  test("update refuses a status outside active|paused", async () => {
    const cap = newCapture();
    const exit = await runWith(
      scheduleUpdateEffectFromArgs(VALID_ID, VALID_ID_2, { status: "sleeping" }),
      { cap, http: httpLayerReturning({}, []) },
    );
    expect(failureOf(exit)?.detail).toContain("status must be active or paused");
  });

  test("an empty schedule list reports itself in human mode", async () => {
    const cap = newCapture();
    const exit = await runWith(
      scheduleListEffectFromArgs(VALID_ID, {}),
      { cap, http: httpLayerReturning({ items: [], next_cursor: null }, []) },
    );
    expect(Exit.isSuccess(exit)).toBe(true);
    expect(cap.infos.join("\n")).toContain("No schedules for this Fleet.");
  });
});
