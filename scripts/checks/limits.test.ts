import type { Limit } from "./limits.ts";
import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { disagreements, marked, spellings, unmarkedText, written } from "./limits.ts";

const PAGE = "| Row | Limit | Value | Source |\n| CH01 | Sends | 5 min | old |\n| EX01 | A host's own | 100 s | its page |";
const limit = (changed: Partial<Limit> = {}): Limit =>
  ({ file: "rustd/crates/daemon/afd_a/src/lib.rs", line: 2, rows: ["CH01"], name: "SEND_TIMEOUT", value: "Duration::from_secs(300)", ...changed });

const scratch = mkdtempSync(join(tmpdir(), "limits-"));
afterAll(() => rmSync(scratch, { recursive: true, force: true }));

function tree(files: Record<string, string>): string {
  const root = mkdtempSync(join(scratch, "tree-"));
  for (const [file, source] of Object.entries(files)) {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), source);
  }
  return root;
}

describe("marked", () => {
  test("reads the constant, rule, default or schema under each mark", () => {
    const { limits, stray } = marked(tree({
      "rustd/a.rs": `// limit: CH01, DT02
/// How long.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
// not a limit: a unit
const DAY: Duration = Duration::from_hours(24);
struct Asked {
    // limit: CH03
    #[garde(range(min = 1, max = 60))]
    sends: u8,
}
impl Default for Asked {
    fn default() -> Self {
        Self {
            // limit: CH04
            sends: 5,
        }
    }
}
`,
      "cli/src/a.ts": "// limit: CL01\nexport const WAIT_MS = 2 * 1_000;\n// limit: CL02\nconst page = z.object({ rows: z.array(row).max(50) });\n",
      "ui/packages/app/a.ts": "",
    }));
    expect(limits.map(({ line, rows, name, value }) => [line, rows.join(), name, value])).toEqual([
      [2, "CL01", "WAIT_MS", "2 * 1_000"],
      [4, "CL02", "page", ".max(50)"],
      [3, "CH01,DT02", "SEND_TIMEOUT", "Duration::from_secs(5)"],
      [9, "CH03", "sends", "range(min = 1, max = 60)"],
      [15, "CH04", "sends", "5"],
    ]);
    expect(stray).toEqual([]);
  });

  test("names a mark that stands above nothing", () => {
    const { stray } = marked(tree({ "rustd/a.rs": "// limit: CH01\nfn go() {}\n", "cli/src/a.ts": "", "ui/packages/app/a.ts": "" }));
    expect(stray).toEqual(["rustd/a.rs:1: this mark stands above no constant, rule or default"]);
  });
});

describe("the page", () => {
  test("gets each row's constants, values and files, and keeps an outside row", () => {
    const page = written(PAGE, [limit(), limit({ name: "NEXT", value: "a | b" }), limit({ file: "cli/src/a.ts", name: "OTHER" })]);
    expect(page).toContain("| CH01 | Sends | 5 min | `SEND_TIMEOUT` = `Duration::from_secs(300)`, `NEXT` = `a \\| b` in `afd_a/src/lib.rs`<br>`OTHER` = `Duration::from_secs(300)` in `cli/src/a.ts` |");
    expect(page).toContain("| 100 s | its page |");
    expect(written(page, [limit()])).toBe(written(PAGE, [limit()]));
  });

  test("agrees when each row says its number", () => {
    expect(disagreements([limit()], PAGE)).toEqual([]);
  });

  test("names a missing row, a row with no mark and a number the row does not say", () => {
    expect(disagreements([limit({ rows: ["ZZ09"] })], PAGE)).toEqual([
      "rustd/crates/daemon/afd_a/src/lib.rs:2 SEND_TIMEOUT = Duration::from_secs(300): the page has no row ZZ09",
      "row CH01: no number in the code is marked with it",
    ]);
    expect(disagreements([limit({ value: "Duration::from_secs(60)" })], PAGE)).toHaveLength(1);
    expect(disagreements([limit({ value: "Duration::from_mins(15)" })], PAGE)).toHaveLength(1);
  });

  test("knows how a person writes a number", () => {
    expect(spellings("8 * 1024 * 1024")).toContain("8 MiB");
    expect(spellings("30_000")).toContain("30 s");
    expect(spellings('"2000ms"')).toContain("2 s");
    expect(spellings("std::time::Duration::from_mins(90)")).toContain("1.5 h");
    expect(spellings("0.90")).toContain("90 percent");
    expect(spellings("range(min = 1, max = 3600)")).toContain("3,600");
    expect(spellings(".max(50)")).toContain("50");
    expect(spellings("OTHER * 2")).toEqual([]);
  });
});

describe("unmarkedText", () => {
  test("asks for a mark in SQL and for the key of a deployed setting", () => {
    const sql = "SELECT 1 LIMIT 1;\n-- LIMIT 99\nSELECT 2 LIMIT 64;\n-- limit: DM05\nSELECT 3 LIMIT 65;\nCHECK (n <= 20971520)";
    expect(unmarkedText("rustd/a.sql", sql, PAGE).map((line) => line.split(":")[1])).toEqual(["3 SELECT 2 LIMIT 64;", "6 CHECK (n <= 20971520)"]);
    const toml = '[server]\nmax_sends = 9 # a\nport = 80\nname = "x"\n# limit: DP01\nkill_timeout = "30s"\n';
    expect(unmarkedText("deploy/fly/a/fly.toml", toml, PAGE)).toHaveLength(1);
    expect(unmarkedText("deploy/fly/a/fly.toml", toml, `${PAGE}\n\`[server] max_sends\``)).toEqual([]);
  });
});
