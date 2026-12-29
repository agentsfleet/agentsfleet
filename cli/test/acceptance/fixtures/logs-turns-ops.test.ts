import { expect, spyOn, test } from "bun:test";
import * as cli from "./cli.js";
import { walkTurnsCursor } from "./logs-turns-ops.ts";

const first = "0195b4ba-8d3a-7f13-8abc-000000000010";
const second = "0195b4ba-8d3a-7f13-8abc-000000000011";
const turn = (id: string) => ({ turn_id: id, created_at: "2026-11-17T11:00:00Z" });
const response = (body: unknown) => ({ stdout: JSON.stringify(body), code: 0, durationMs: 0, stderr: "" });

test("a cursor walk reads distinct turns across pages", async () => {
  const run = spyOn(cli, "runFleetctl")
    .mockResolvedValueOnce(response({ items: [turn(second)], next_cursor: "next" }))
    .mockResolvedValueOnce(response({ items: [turn(first)], next_cursor: null }));
  try {
    const ids = await walkTurnsCursor({}, "fleet");
    expect(ids).toEqual(new Set([second, first]));
    expect(run.mock.calls[1]?.[0]).toEqual(["fleet", "turns", "fleet", "--limit", "1", "--cursor", "next", "--json"]);
  } finally { run.mockRestore(); }
});

test("the cursor on the last full page can lead to an empty final page", async () => {
  const run = spyOn(cli, "runFleetctl")
    .mockResolvedValueOnce(response({ items: [turn(second)], next_cursor: "next" }))
    .mockResolvedValueOnce(response({ items: [turn(first)], next_cursor: "last" }))
    .mockResolvedValueOnce(response({ items: [], next_cursor: null }));
  try {
    expect(await walkTurnsCursor({}, "fleet")).toEqual(new Set([second, first]));
    expect(run.mock.calls[2]?.[0]).toEqual(["fleet", "turns", "fleet", "--limit", "1", "--cursor", "last", "--json"]);
  } finally { run.mockRestore(); }
});

test("the first and all nonterminal pages must contain exactly one turn", async () => {
  for (const [index, page] of [
    [0, { items: [], next_cursor: null }],
    [1, { items: [turn(first), turn(second)], next_cursor: null }],
    [1, { items: [], next_cursor: "another" }],
  ] as const) {
    const run = spyOn(cli, "runFleetctl");
    if (index === 1) run.mockResolvedValueOnce(response({ items: [turn(second)], next_cursor: "next" }));
    run.mockResolvedValueOnce(response(page));
    try {
      await expect(walkTurnsCursor({}, "fleet")).rejects.toMatchObject({
        name: "AssertionError", code: "ERR_ASSERTION", expected: 1, actual: page.items.length,
        message: expect.stringContaining(`expected one turn on page ${index}`),
      });
    } finally { run.mockRestore(); }
  }
});

test("invalid rows or cursors must fail the walk instead of ending it as an empty page", async () => {
  for (const page of [
    { items: {}, next_cursor: null }, { items: [{}], next_cursor: null },
    { items: [turn(first)], next_cursor: false }, { items: [turn(first)], next_cursor: "" },
  ]) {
    const run = spyOn(cli, "runFleetctl").mockResolvedValue(response(page));
    try {
      await expect(walkTurnsCursor({}, "fleet")).rejects.toThrow(/items|next_cursor/);
    } finally { run.mockRestore(); }
  }
});

test("a fresh cursor cannot hide the same turn returned twice", async () => {
  const run = spyOn(cli, "runFleetctl")
    .mockResolvedValueOnce(response({ items: [turn(first)], next_cursor: "next" }))
    .mockResolvedValueOnce(response({ items: [turn(first)], next_cursor: null }));
  try {
    await expect(walkTurnsCursor({}, "fleet")).rejects.toThrow("repeated turn");
  } finally { run.mockRestore(); }
});

test("a repeated cursor fails even if both pages contain distinct turns", async () => {
  const run = spyOn(cli, "runFleetctl")
    .mockResolvedValueOnce(response({ items: [turn(first)], next_cursor: "again" }))
    .mockResolvedValueOnce(response({ items: [turn(second)], next_cursor: "again" }));
  try {
    await expect(walkTurnsCursor({}, "fleet")).rejects.toThrow("repeated cursor");
  } finally { run.mockRestore(); }
});
