import type {Options, Result} from "./model";
import {execFileSync} from "node:child_process";
import {mkdirSync, mkdtempSync, readFileSync, writeFileSync} from "node:fs";
import {resolve, join} from "node:path";
import {parseArgs} from "node:util";
import {z} from "zod";
import {inventory, select, changes, digest} from "./manifest";
import {differences, FIXED_TIME} from "./model";
import {report} from "./report";
import {workflows} from "./workflows";

const ROOT = resolve(import.meta.dirname, "../../../..");
const DIR = resolve(ROOT, ".tmp/fleet-prism");
const APP = resolve(ROOT, "ui/packages/app");
const text = {type: "string"} as const;
const flag = {type: "boolean"} as const;
const {values: v} = parseArgs({
  args: Bun.argv.slice(2),
  options: {
    fleet: text,
    case: text,
    out: text,
    reference: text,
    baseline: text,
    inventory: flag,
    "reference-only": flag,
    target: text,
    map: text,
    theme: text,
    width: text,
    motion: flag,
    workflows: flag,
    help: flag,
  },
});
if (v.help) {
  console.log(
    "Fleet Prism • bun .agents/skills/fleet-prism/scripts/run.ts [--fleet NAME] [--case HASH] [--inventory | --reference-only | --target URL --map FILE] [--baseline DIR] [--out DIR] [--theme light|dark] [--width 1440|390|320] [--motion] [--reference FILE] [--workflows]",
  );
  process.exit(0);
}
const args = Bun.argv.slice(2);
const json = (file: string) => JSON.parse(readFileSync(file, "utf8"));
const git = (...argv: string[]) => execFileSync("git", argv, {cwd: ROOT, encoding: "utf8"}).trim();

function config(): Options {
  if ([v.inventory, v["reference-only"], v.target].filter(Boolean).length > 1) throw new Error("Select one mode");
  if (v.target) {
    const url = new URL(v.target);
    if (
      url.username ||
      url.password ||
      url.search ||
      url.hash ||
      !/^\/w\/[\w-]+(\/fleets)?\/?$/.test(url.pathname) ||
      (url.protocol !== "https:" && !(url.protocol === "http:" && ["localhost", "127.0.0.1"].includes(url.hostname)))
    )
      throw new Error("Use a workspace URL ending in /w/ID or /w/ID/fleets without credentials or query strings");
  }
  if (v.map && !v.target) throw new Error("--map requires --target");
  const cases = v.map
    ? z.record(z.string(), z.object({id: z.string().regex(/^[\w-]+$/), selector: z.string().min(1)})).parse(json(v.map))
    : undefined;
  const reference = resolve(v.reference ?? join(ROOT, "docs/human_app.html"));
  const manifest = inventory(reference);
  const selected = select(manifest, v.fleet, v.case);
  const mode = v.inventory ? "inventory" : v["reference-only"] ? "reference" : v.target ? "workspace" : "fixtures";
  const widths = v.width ? [Number(z.enum(["1440", "390", "320"]).parse(v.width))] : [1440, 390, 320];
  const parent = resolve(v.out ?? DIR);
  mkdirSync(parent, {recursive: true});
  const output = mkdtempSync(join(parent, new Date().toISOString().replaceAll(":", "-") + "-"));
  return {
    manifest,
    selected,
    mode,
    reference,
    output,
    target: v.target,
    cases,
    baseline: v.baseline ? resolve(v.baseline) : undefined,
    motion: !!v.motion,
    widths,
    themes: v.theme ? [z.enum(["dark", "light"]).parse(v.theme)] : ["dark", "light"],
  };
}

async function run() {
  const settings = config();
  const {output, manifest, baseline} = settings;
  const save = (file: string, value: unknown) => writeFileSync(join(output, file), JSON.stringify(value, null, 2) + "\n");
  const prior = baseline ? json(join(baseline, "run.json")) : undefined;
  const issues = [...new Set([...manifest.issues, ...changes(manifest), ...(prior ? changes(manifest, prior.manifest) : [])])];
  if (prior && (prior.mode !== settings.mode || prior.motion !== settings.motion || prior.target !== settings.target))
    throw new Error("Baseline must use the same mode, motion and target");
  const metadata = {
    revision: git("rev-parse", "HEAD"),
    dirty: !!git("status", "--porcelain"),
    clock: FIXED_TIME,
    fixtureHash: digest(readFileSync(join(ROOT, "tests/fixtures/fleet-tool-cases.json"))),
    args,
    bun: Bun.version,
  };
  save("run.json", {...settings, ...metadata, locale: "en-US", timezone: "UTC", scale: 1, mask: [], pixelTolerance: 0});
  mkdirSync(join(output, "images"));
  const journal = join(output, "observations.jsonl");
  writeFileSync(journal, "");
  console.log("Fleet Prism", settings.mode, settings.selected.length, "placements", output);
  const test = await Bun.spawn(
    ["bunx", "--bun", "playwright", "test", "--config", join(import.meta.dirname, "playwright.config.ts")],
    {cwd: APP, env: {...process.env, PRISM_DIR: output}, stdout: "inherit", stderr: "inherit"},
  ).exited;
  if (test) issues.push("Browser runner did not complete. See Playwright output.");
  const results = readFileSync(journal, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line) as Result);
  if (v.workflows && (await workflows(output))) issues.push("Interaction checks failed. Inspect workflow-evidence/tests.json");
  if (prior?.fixtureHash && prior.fixtureHash !== metadata.fixtureHash) issues.push("Tool fixtures changed since baseline");
  const before = baseline ? json(join(baseline, "results.json")) : [];
  const delta = baseline ? differences(before, results) : [];
  if (baseline && delta.some((x) => x.change === "missing")) issues.push("Missing observations since the baseline");
  save("comparison.json", delta);
  save("results.json", results);
  return report(settings, results, issues, delta, metadata);
}
process.exitCode = await run();
