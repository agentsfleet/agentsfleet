import { readFileSync } from "node:fs";
import { expect, test } from "bun:test";
import { replyText } from "../src/commands/fleet/reply-text.ts";
import { ColorMode } from "../src/output/capability.ts";
import { makeNoop } from "./helpers-cli-state.ts";

const fixture = readFileSync(new URL("../../rustd/guffbolt/tests/fixtures/markdown-torture-test.md", import.meta.url), "utf8");

test("pipes preserve source and terminal output fits the current width without color", () => {
  expect(replyText(fixture, undefined)).toBe(fixture);
  for (const columns of [40, 80, 120]) {
    const screen = {stream: Object.assign(makeNoop(), {columns}), style: {mode: ColorMode.NONE}};
    const text = replyText(fixture, screen);
    expect(text).toContain("Release notes\n=============");
    expect(text).toContain("👩🏽‍💻");
    expect(text).toContain("தமிழ்");
    expect(text).toContain("  return");
    expect(text).not.toContain("\x1b");
    for (const line of text.split("\n")) expect(Bun.stringWidth(line)).toBeLessThanOrEqual(columns);
  }
});

test("terminal styling cannot enable injected hyperlinks or directional overrides", () => {
  const screen = {stream: makeNoop(), style: {mode: ColorMode.BASIC16}};
  const text = replyText("**Hello** \x1b]8;;https://example.org\x07text\x1b]8;;\x07 &#x202e; &#27;[2J", screen);
  expect(text).toContain("Hello");
  expect(text).not.toMatch(/\x1b\]|\x1b\[2J|\u202e|\x07/u);
});
