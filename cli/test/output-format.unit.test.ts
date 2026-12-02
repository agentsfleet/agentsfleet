// Unit tests for src/output/format.js — table, key-value, section,
// evidence-line rendering. Width-aware, alignment-aware.

import { describe, test, expect } from "bun:test";
import {
  formatTable,
  formatKeyValue,
  formatSection,
  formatEvidence,
  cell,
  EMPTY_CELL,
} from "../src/output/format.ts";
import { ColorMode } from "../src/output/capability.ts";

const ESC = "\u001b";

const PLAIN = { mode: ColorMode.NONE };
const STYLED = { mode: ColorMode.XTERM256 };

function stripAnsi(str: string): string {
  return str.replace(/\x1b\[[0-9;]*m/g, "");
}

describe("cell — one glyph for nothing, across every table", () => {
  test("a non-empty string is its own cell", () => {
    expect(cell("ready")).toBe("ready");
  });

  // The three ways the wire says "nothing". They render identically, which is
  // the whole point of one shared glyph: a reader scanning a column never has
  // to decide whether an empty string means something a null does not.
  test("null, undefined and the empty string all render the glyph", () => {
    expect(cell(null)).toBe(EMPTY_CELL);
    expect(cell(undefined)).toBe(EMPTY_CELL);
    expect(cell("")).toBe(EMPTY_CELL);
  });
});

describe("formatSection — bold default, NEVER pulse", () => {
  test("section title is bold default text — chrome, not currency", () => {
    const out = formatSection("Workspace", STYLED);
    expect(out).toContain(`${ESC}[1mWorkspace${ESC}[0m`);
    // Pulse-currency invariant: section titles do not use pulse-cyan.
    expect(out).not.toContain("38;5;79");
  });

  test("rule below the title uses subtle-grey (256:244)", () => {
    const out = formatSection("Hi", STYLED);
    expect(out).toContain("38;5;244");
  });

  test("plain mode: title + rule on consecutive lines, no escapes", () => {
    expect(formatSection("Hi", PLAIN)).toBe("\nHi\n──\n");
  });

  test("the rule spans the title's display columns", () => {
    expect(formatSection("队🙂", PLAIN)).toBe("\n队🙂\n────\n");
  });
});

describe("formatEvidence — three-token split", () => {
  test("EVIDENCE label in evidence-amber, ref in default text, quote in muted", () => {
    const out = formatEvidence("cd_logs:281–294", "ENOSPC", STYLED);
    // Evidence label
    expect(out).toContain(`${ESC}[38;5;220mEVIDENCE`);
    // Source ref preserved verbatim
    expect(stripAnsi(out)).toContain("cd_logs:281–294");
    // Quote in muted (256:102)
    expect(out).toContain("38;5;102");
    expect(stripAnsi(out)).toContain('— "ENOSPC"');
  });

  test("plain mode renders the canonical string", () => {
    expect(formatEvidence("cd_logs:1", "boom", PLAIN)).toBe(
      'EVIDENCE cd_logs:1 — "boom"',
    );
  });
});

describe("formatKeyValue", () => {
  test("aligns labels to the longest key", () => {
    const out = formatKeyValue(
      [
        ["short", "1"],
        ["longer-key", "2"],
      ],
      PLAIN,
    );
    expect(out).toContain("short     "); // padded to 10 chars
    expect(out).toContain("longer-key");
  });

  test("empty rows return empty string", () => {
    expect(formatKeyValue([], PLAIN)).toBe("");
  });

  test("structured output strips terminal controls", () => {
    const out = formatKeyValue(
      [["workspace", "line\nbreak\u001b[31m\u0085\u2028\u2029\u202espoof"]],
      PLAIN,
    );
    expect(out).not.toContain("\u001b");
    expect(out).not.toContain("\u0085");
    expect(out).not.toContain("\u2028");
    expect(out).not.toContain("\u2029");
    expect(out).not.toContain("\u202e");
    expect(out.split("\n")).toHaveLength(2);
    expect(out).toContain("line break [31m ");
  });
});

describe("formatTable — wide terminal renders horizontal layout", () => {
  const COLUMNS = [
    { key: "name", label: "NAME" },
    { key: "status", label: "STATUS" },
  ];
  const ROWS = [
    { name: "platform-ops", status: "LIVE" },
    { name: "db-backup", status: "PARKED" },
  ];

  test("wide terminal (widthHint=120) renders header + rule + rows", () => {
    const out = formatTable(COLUMNS, ROWS, { ...PLAIN, widthHint: 120 });
    const lines = out.split("\n").filter((l) => l !== "");
    expect(lines[0]).toContain("NAME");
    expect(lines[0]).toContain("STATUS");
    expect(lines[1]).toMatch(/^─+/); // rule
    expect(lines[2]).toContain("platform-ops");
    expect(lines[3]).toContain("db-backup");
  });

  test("table header is bold, NOT pulse-cyan (chrome rule)", () => {
    const out = formatTable(COLUMNS, ROWS, { ...STYLED, widthHint: 120 });
    expect(out).toContain(`${ESC}[1m`); // bold open
    expect(out).not.toContain("38;5;79"); // no pulse-cyan in headers
  });

  test("aligns adjacent statuses for wide and combined characters", () => {
    const rows = [
      {name: "小队", status: "online"},
      {name: "🧑‍💻", status: "offline"},
      {name: "e\u0301", status: "ready"},
    ];
    const lines = formatTable(COLUMNS, rows, PLAIN).split("\n").slice(2);
    const starts = rows.map(({status}, index) => {
      const line = lines[index] ?? "";
      const start = line.indexOf(status);
      expect(start).toBeGreaterThan(0);
      return Bun.stringWidth(line.slice(0, start));
    });
    expect(new Set(starts).size).toBe(1);
  });

  test("empty rows → '(none)' in subtle-grey", () => {
    const out = formatTable(COLUMNS, [], PLAIN);
    expect(out).toBe("(none)\n");
  });

  test("wide rows cannot inject terminal controls or forged lines", () => {
    const out = formatTable(
      COLUMNS,
      [{ name: "line\nbreak\u001b[31m\u0085\u2066spoof", status: "LIVE" }],
      { ...PLAIN, widthHint: 120 },
    );
    expect(out).not.toContain("\u001b");
    expect(out).not.toContain("\u0085");
    expect(out).not.toContain("\u2066");
    expect(out).toContain("line break [31m ");
  });
});

describe("formatTable — narrow terminal collapses to vertical layout", () => {
  const COLUMNS = [
    { key: "name", label: "NAME" },
    { key: "status", label: "STATUS" },
    { key: "events", label: "EVENTS" },
  ];
  const ROWS = [{ name: "platform-ops", status: "LIVE", events: "142" }];

  test.each([119, 120])("fits the full table to a %i-column terminal", width => {
    const value = "n".repeat(110);
    const out = formatTable([{key: "name", label: "NAME"}, {key: "state", label: "STATE"}],
      [{name: value, state: "CORDONED"}], {...PLAIN, widthHint: width});
    expect(out).toContain(value);
    expect(out).toContain("CORDONED");
    expect(out.includes("─")).toBe(width === 120);
    expect(out.split("\n").every(line => line.length <= width)).toBe(true);
  });

  test("widthHint=40 switches to vertical key:value layout", () => {
    const out = formatTable(COLUMNS, ROWS, { ...PLAIN, widthHint: 40 });
    // Each column rendered as a "  LABEL    value" line; no horizontal rule.
    expect(out).toContain("NAME  ");
    expect(out).toContain("platform-ops");
    expect(out).not.toMatch(/^─/m);
  });

  test("narrow rows cannot inject terminal controls or forged lines", () => {
    const out = formatTable(
      COLUMNS,
      [
        {
          name: "line\nbreak\u001b[31m\u0085\u200fspoof",
          status: "LIVE",
          events: "1",
        },
      ],
      { ...PLAIN, widthHint: 40 },
    );
    expect(out).not.toContain("\u001b");
    expect(out).not.toContain("\u0085");
    expect(out).not.toContain("\u200f");
    expect(out).toContain("line break [31m ");
  });
});

describe("formatTable — alignment", () => {
  test("numeric columns right-align", () => {
    const COLUMNS = [{ key: "count", label: "COUNT" }];
    const ROWS = [{ count: "1" }, { count: "100" }];
    const out = formatTable(COLUMNS, ROWS, { ...PLAIN, widthHint: 100 });
    // The "1" row should have leading whitespace to right-align under the
    // wider "100".
    const lines = out.split("\n").filter((l) => l !== "");
    const oneRow = lines.find((l) => l.includes("1") && !l.includes("100"));
    expect(oneRow).toMatch(/^ +1$/);
  });

  test("text columns left-align by default", () => {
    const COLUMNS = [{ key: "name", label: "NAME" }];
    const ROWS = [{ name: "alpha" }, { name: "longer-name" }];
    const out = formatTable(COLUMNS, ROWS, { ...PLAIN, widthHint: 100 });
    const lines = out.split("\n").filter((l) => l !== "");
    const alphaRow = lines.find((l) => l.startsWith("alpha"));
    expect(alphaRow).toMatch(/^alpha +$/);
  });

  test("explicit align='right' override", () => {
    const COLUMNS = [{ key: "v", label: "V", align: "right" as const }];
    const ROWS = [{ v: "abc" }, { v: "longer" }];
    const out = formatTable(COLUMNS, ROWS, { ...PLAIN, widthHint: 100 });
    const lines = out.split("\n").filter((l) => l !== "");
    const abcRow = lines.find(
      (l) => l.includes("abc") && !l.includes("longer"),
    );
    expect(abcRow).toMatch(/^ +abc$/);
  });
});
