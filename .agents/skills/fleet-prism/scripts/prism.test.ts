import {afterAll, expect, test} from "bun:test";
import {mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join, resolve} from "node:path";
import {changes, inventory, select} from "./manifest";
import {differences, result} from "./model";
import {report} from "./report";

const root = resolve(import.meta.dirname, "../../../..");
const html = join(root, "docs/human_app.html");
const original = readFileSync(html, "utf8");
const current = inventory(html);
const scratch = mkdtempSync(join(tmpdir(), "fleet-prism-test-"));
afterAll(() => rmSync(scratch, {recursive: true, force: true}));

function mutation(name: string, before: string, after: string) {
  expect(original).toContain(before);
  const path = join(scratch, name + ".html");
  writeFileSync(path, original.replace(before, after));
  return path;
}

test("preserves exact parent names and all five repeated audit stages", () => {
  expect(current.issues).toEqual([]);
  expect(changes(current)).toEqual([]);
  expect(current.fleets).toHaveLength(10);
  expect(current.cases.filter((c) => !c.audit)).toHaveLength(126);
  const repeat = select(current, "Run a release tool audit");
  expect(repeat).toHaveLength(77);
  expect(new Set(repeat.map((c) => c.section)).size).toBe(5);
  expect(select(current, undefined, "#tool-file_read")).toHaveLength(2);
  expect(select(current, "Manage saved preferences")).toHaveLength(4);
  expect(() => select(current, "manage saved preferences")).toThrow("No exact");
  expect(() => select(current, "Release watch ")).toThrow("No exact");
});

test("detects a renamed fleet and a removed placement independently of the digest", () => {
  const renamed = inventory(
    mutation("renamed", '"name": "Restore and verify",\n      "sections"', '"name": "Restore tests",\n      "sections"'),
  );
  expect(changes(renamed).some((n) => n.startsWith("Renamed fleet #linkwarden-restore"))).toBeTrue();
  const missing = inventory(mutation("missing", '            "chat-stopped",', ""));
  expect(changes(missing)).toContain("Missing linkwarden-restore/chat-stopped");
  expect(missing.issues).toContain("Unassigned case #chat-stopped");
});

test("distinguishes moved and retitled cases and reports duplicate names", () => {
  const revised = structuredClone(current);
  revised.cases[0].position++;
  revised.cases[0].title += "!";
  expect(changes(revised).map((n) => n.split(" ")[0])).toEqual(["Renamed", "Moved"]);
  const duplicate = inventory(
    mutation("duplicate", '"name": "Restore and verify",\n      "sections"', '"name": "Release watch",\n      "sections"'),
  );
  expect(duplicate.issues).toContain("Duplicate fleet name");
});

test("compares outcomes by stable keys and flags missing evidence", () => {
  const rows = current.cases.slice(0, 4).map((c) => result(c, "dark", 1440, "visible"));
  const [first, second, , last] = rows;
  const delta = differences([{...first, status: "FAIL"}, second, rows[2]], [first, second, last]);
  expect(delta.map((d) => d.change)).toEqual(["resolved", "unchanged", "new", "missing"]);
  const options = {
    reference: html,
    output: scratch,
    manifest: current,
    selected: [current.cases[0]],
    motion: false,
    themes: ["dark" as const],
    widths: [1440],
    mode: "fixtures" as const,
  };
  const row = {...first, title: "<script>alert(1)</script>", reason: "=SUM(A1)"};
  expect(report(options, [row], [], [], {revision: "fake"})).toBe(1);
  expect(readFileSync(join(scratch, "index.html"), "utf8")).not.toContain(row.title);
  expect(readFileSync(join(scratch, "cases.csv"), "utf8")).toContain("'=SUM(A1)");
});

test("Chromium catches a red question heading even when the reference digest also changes", async () => {
  const file = mutation("color", "--orchid: #c2b6ff;", "--orchid: #ffb6bb;");
  const out = join(scratch, "color");
  const run = Bun.spawn(
    [
      "bun",
      join(import.meta.dirname, "run.ts"),
      "--case",
      "linkwarden-question",
      "--reference",
      file,
      "--theme",
      "dark",
      "--width",
      "1440",
      "--reference-only",
      "--out",
      out,
    ],
    {cwd: root, stdout: "inherit", stderr: "inherit"},
  );
  expect(await run.exited).toBe(1);
  const observations = readFileSync(join(out, readdirSync(out)[0], "results.json"), "utf8");
  expect(observations).toContain("Question heading should be purple");
}, 60_000);
