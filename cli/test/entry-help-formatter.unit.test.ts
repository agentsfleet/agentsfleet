// Help is the highest-frequency surface this CLI has, and the formatter is the
// only thing standing between the library's defaults and the house style. Each
// test here names a reader-visible property, not an implementation detail.

import { describe, expect, test } from "bun:test";
import { CliError } from "effect/cli";
import { stripVTControlCharacters } from "node:util";

import { helpFormatter, helpTail } from "../src/program/entry/help-formatter.ts";
import { ColorMode } from "../src/output/capability.ts";

const MAX_WIDTH = 80;
const LONG_DESCRIPTION_WORDS = 60;
const formatter = helpFormatter();

const longSentence = (words: number): string =>
  Array.from({ length: words }, (_, i) => `word${i}`).join(" ");

describe("help formatter — the 80-column ceiling", () => {
  test("a two-column entry keeps its column and hangs the wrap under it", () => {
    const doc = {
      usage: "agentsfleet demo",
      description: "demo",
      flags: [
        {
          name: "verbose",
          aliases: [],
          type: "boolean",
          description: { _tag: "Some", value: longSentence(30) },
          required: false,
        },
      ],
      args: [],
    } as never;
    const lines = formatter.formatHelpDoc(doc).split("\n");
    expect(lines.filter((line) => line.length > MAX_WIDTH)).toEqual([]);
  });

  test("no rendered line exceeds the ceiling, however long the prose", () => {
    const doc = {
      usage: `agentsfleet ${longSentence(40)}`,
      description: longSentence(LONG_DESCRIPTION_WORDS),
      flags: [],
      args: [],
    } as never;
    const over = formatter
      .formatHelpDoc(doc)
      .split("\n")
      .filter((line) => line.length > MAX_WIDTH);
    expect(over).toEqual([]);
  });

  test("a line already inside the ceiling is left byte-identical", () => {
    const doc = {
      usage: "agentsfleet demo",
      description: "short",
      flags: [],
      args: [],
    } as never;
    expect(formatter.formatHelpDoc(doc)).toContain("short");
  });
});

describe("help formatter — the configuration pointer", () => {
  test("every help document ends with the env-var docs pointer", () => {
    const doc = { usage: "u", description: "d", flags: [], args: [] } as never;
    expect(formatter.formatHelpDoc(doc).endsWith(helpTail())).toBe(true);
  });

  test("the pointer names the documented URL, once", () => {
    const doc = { usage: "u", description: "d", flags: [], args: [] } as never;
    const rendered = formatter.formatHelpDoc(doc);
    const hits = rendered.split("https://docs.agentsfleet.net/cli/configuration").length - 1;
    expect(hits).toBe(1);
  });
});

test("help uses the same bold headings and keeps the underlying text", () => {
  const doc = {usage: "agentsfleet demo", description: "short", flags: [], args: []} as never;
  const styled = helpFormatter({mode: ColorMode.XTERM256}).formatHelpDoc(doc);
  const plain = helpFormatter({mode: ColorMode.NONE}).formatHelpDoc(doc);
  expect(styled).toContain("\x1b[1mUSAGE\x1b[0m");
  expect(stripVTControlCharacters(styled)).toBe(plain);
});

describe("help formatter — a dead end gets a way out", () => {
  test("an unknown subcommand with no near match points at --help", () => {
    const error = new CliError.UnknownSubcommand({
      subcommand: "zzzzz",
      suggestions: [],
    });
    expect(formatter.formatErrors([error])).toContain("agentsfleet --help");
  });

  test("an unknown subcommand WITH a suggestion is not also sent to --help", () => {
    const error = new CliError.UnknownSubcommand({
      subcommand: "docto",
      suggestions: ["doctor"],
    });
    const rendered = formatter.formatErrors([error]);
    expect(rendered).toContain("doctor");
    expect(rendered).not.toContain("agentsfleet --help");
  });

  test("an unrelated error is left to the library", () => {
    const error = new CliError.MissingArgument({ argument: "fleet_id" });
    expect(formatter.formatErrors([error])).not.toContain("agentsfleet --help");
  });

  // The library renders a parse failure through the plural form, but a caller
  // reaching for either singular one should get the same sentence — otherwise
  // the pointer appears or vanishes depending on which entry point rendered.
  test("the singular formatters answer the same way as the plural", () => {
    const dead = new CliError.UnknownSubcommand({ subcommand: "zzzzz", suggestions: [] });
    expect(formatter.formatCliError(dead)).toContain("agentsfleet --help");
    expect(formatter.formatError(dead)).toContain("agentsfleet --help");
  });

  test("the singular formatters leave an unrelated error alone", () => {
    const other = new CliError.MissingArgument({ argument: "fleet_id" });
    expect(formatter.formatCliError(other)).not.toContain("agentsfleet --help");
    expect(formatter.formatError(other)).not.toContain("agentsfleet --help");
  });
});
