import { describe, expect, test } from "bun:test";
import { Cause, Effect, Exit, Option } from "effect";
import {
  parseRequestedLimit,
  readLimitedPages,
  SERVER_PAGE_MAX,
} from "../src/lib/every-page.ts";

describe("parseRequestedLimit", () => {
  test("parses positive integers and returns undefined for missing, non-numeric, or non-positive values", () => {
    expect(parseRequestedLimit(undefined)).toBeUndefined();
    expect(parseRequestedLimit(250)).toBe(250);
    expect(parseRequestedLimit(0)).toBeUndefined();
    expect(parseRequestedLimit(" 150 ")).toBe(150);
    expect(parseRequestedLimit("0")).toBeUndefined();
    expect(parseRequestedLimit("250abc")).toBeUndefined();
    expect(parseRequestedLimit("abc")).toBeUndefined();
  });
});

describe("readLimitedPages", () => {
  test("issues one request when limit is omitted or within SERVER_PAGE_MAX", async () => {
    const calls: Array<{ limit: number | undefined; cursor: string | undefined }> = [];
    const result = await Effect.runPromise(
      readLimitedPages("fleet", SERVER_PAGE_MAX, "cur0", (pageLimit, cursor) => {
        calls.push({ limit: pageLimit, cursor });
        return Effect.succeed({ items: [1, 2], next_cursor: "cur1" });
      }),
    );
    expect(calls).toEqual([{ limit: 100, cursor: "cur0" }]);
    expect(result).toEqual({ items: [1, 2], next_cursor: "cur1" });
  });

  test("walks consecutive cursors up to requestedLimit when limit exceeds SERVER_PAGE_MAX", async () => {
    const calls: Array<{ limit: number | undefined; cursor: string | undefined }> = [];
    const result = await Effect.runPromise(
      readLimitedPages("fleet", 250, undefined, (pageLimit, cursor) => {
        calls.push({ limit: pageLimit, cursor });
        const count = pageLimit ?? 0;
        const start = calls.length === 1 ? 0 : calls.length === 2 ? 100 : 200;
        const items = Array.from({ length: count }, (_, idx) => start + idx);
        const next_cursor = calls.length === 1 ? "c1" : calls.length === 2 ? "c2" : "c3";
        return Effect.succeed({ items, next_cursor });
      }),
    );
    expect(calls).toEqual([
      { limit: 100, cursor: undefined },
      { limit: 100, cursor: "c1" },
      { limit: 50, cursor: "c2" },
    ]);
    expect(result.items).toHaveLength(250);
    expect(result.next_cursor).toBe("c3");
  });

  test("stops early on null next_cursor and supports custom itemsKey", async () => {
    const result = await Effect.runPromise(
      readLimitedPages(
        "model",
        250,
        undefined,
        (_pageLimit, cursor) =>
          Effect.succeed(
            cursor === undefined
              ? { models: ["a", "b"], next_cursor: "m1" }
              : { models: ["c"], next_cursor: null },
          ),
        "models",
      ),
    );
    expect(result).toEqual({ models: ["a", "b", "c"], next_cursor: null });
  });

  test("stops immediately when a server returns an empty page even if next_cursor is present", async () => {
    let calls = 0;
    const result = await Effect.runPromise(
      readLimitedPages("fleet", 250, undefined, () => {
        calls += 1;
        return Effect.succeed({ items: [], next_cursor: `empty-${calls}` });
      }),
    );
    expect(calls).toBe(1);
    expect(result).toEqual({ items: [], next_cursor: "empty-1" });
  });

  test("fails immediately when the first page echoes initialCursor", async () => {
    const exit = await Effect.runPromiseExit(
      readLimitedPages("fleet", 250, "start-cur", () =>
        Effect.succeed({ items: [1], next_cursor: "start-cur" }),
      ),
    );
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const err = Option.getOrThrow(Cause.findErrorOption(exit.cause));
      expect(err).toMatchObject({ _tag: "ServerError", code: "LIST_CURSOR_REPEATED" });
    }
  });
});
