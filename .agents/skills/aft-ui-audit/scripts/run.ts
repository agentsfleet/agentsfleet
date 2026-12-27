import type {Options, Result} from "./model";
import {execFileSync} from "node:child_process";
import {mkdirSync, mkdtempSync, readFileSync, writeFileSync} from "node:fs";
import {join, relative, resolve} from "node:path";
import {parseArgs} from "node:util";
import {z} from "zod";
import {changes, digest, inventory, select} from "./manifest";
import {differences, FIXED_TIME, THEMES} from "./model";
import {report} from "./report";
import {workflows} from "./workflows";

export const recordedCase = z.object({
  id: z.string().regex(/^[\w-]+$/),
  selector: z.string().min(1),
  files: z.array(z.object({
    turnId: z.uuidv7(), artifactId: z.uuidv7(),
    sha256: z.string().regex(/^[a-f0-9]{64}$/),
    sizeBytes: z.number().int().min(0).max(8 * 1024 * 1024),
  }).strict()).min(1).optional(),
});

export const DEV_APP_ORIGIN = "https://app-dev.agentsfleet.net";
const ROOT = resolve(import.meta.dirname, "../../../..");
const DIR = resolve(ROOT, ".tmp/aft-ui-audit");
const APP = resolve(ROOT, "ui/packages/app");
const text = {type: "string"} as const;
const flag = {type: "boolean"} as const;

export type ParsedFlags = {
  fleet?: string;
  case?: string;
  out?: string;
  reference?: string;
  baseline?: string;
  inventory?: boolean;
  "reference-only"?: boolean;
  local?: boolean;
  workspace?: string;
  target?: string;
  map?: string;
  theme?: string;
  width?: string;
  motion?: boolean;
  workflows?: boolean;
  "skip-core-checks"?: boolean;
  help?: boolean;
};

export function resolveTargetUrl(v: Pick<ParsedFlags, "target" | "workspace">, envWorkspace?: string) {
  if (v.target && v.workspace) throw new Error("Specify either --target or --workspace, not both");
  const ws = v.workspace ?? envWorkspace;
  const raw = v.target ?? (ws ? `${DEV_APP_ORIGIN}/w/${ws}/fleets` : undefined);
  if (!raw) return undefined;
  const url = new URL(raw);
  if (
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    !/^\/w\/[\w-]+(\/fleets)?\/?$/.test(url.pathname) ||
    (url.protocol !== "https:" && !(url.protocol === "http:" && ["localhost", "127.0.0.1"].includes(url.hostname)))
  ) {
    throw new Error("Use a workspace URL ending in /w/ID or /w/ID/fleets without credentials or query strings");
  }
  return url.href;
}

export function resolveMode(v: ParsedFlags, envWorkspace?: string): {mode: Options["mode"]; target?: string} {
  const modeFlags = [v.inventory, v["reference-only"], v.local, Boolean(v.target || v.workspace)].filter(Boolean).length;
  if (modeFlags > 1) throw new Error("Select one mode (--inventory, --reference-only, --local, or --workspace/--target)");
  if (v.inventory) return {mode: "inventory"};
  if (v["reference-only"]) return {mode: "reference"};
  if (v.local) {
    if (v.map) throw new Error("--map requires live workspace mode (--workspace or --target)");
    return {mode: "fixtures"};
  }
  const target = resolveTargetUrl(v, envWorkspace);
  if (!target) {
    throw new Error(
      `aft-ui-audit defaults to live dev (${DEV_APP_ORIGIN}). Pass --workspace <ID> (or AFT_UI_AUDIT_WORKSPACE) or --target <URL>, or pass --local for the offline fixture harness.`,
    );
  }
  return {mode: "workspace", target};
}

const json = (file: string) => JSON.parse(readFileSync(file, "utf8"));
const git = (...argv: string[]) => execFileSync("git", argv, {cwd: ROOT, encoding: "utf8"}).trim();

/** Which page was read, for the reader of the report. Nothing compares it with a stored one. */
function provenance(file: string) {
  if (relative(ROOT, file).startsWith("..")) return {commit: "outside this checkout", edited: false};
  return {commit: git("log", "-1", "--format=%H", "--", file), edited: !!git("status", "--porcelain", "--", file)};
}

export function auditWidths(width?: string) {
  return width ? [Number(z.enum(["1440", "390", "375", "320"]).parse(width))] : [1440, 390, 320];
}

async function config(v: ParsedFlags): Promise<Options> {
  const {mode, target} = resolveMode(v, process.env.AFT_UI_AUDIT_WORKSPACE);
  if (v.map && mode !== "workspace") throw new Error("--map requires live workspace mode (--workspace or --target)");
  const cases = v.map
    ? z.record(z.string(), recordedCase).parse(json(v.map))
    : undefined;
  const reference = resolve(v.reference ?? join(ROOT, "docs/human_app.html"));
  const manifest = await inventory(reference);
  const selected = select(manifest, v.fleet, v.case);
  const widths = auditWidths(v.width);
  const parent = resolve(v.out ?? DIR);
  mkdirSync(parent, {recursive: true});
  const output = mkdtempSync(join(parent, new Date().toISOString().replaceAll(":", "-") + "-"));
  return {
    manifest,
    selected,
    mode,
    reference,
    output,
    target,
    cases,
    baseline: v.baseline ? resolve(v.baseline) : undefined,
    motion: !!v.motion,
    widths,
    themes: v.theme ? [z.enum(THEMES).parse(v.theme)] : [...THEMES],
    skipCoreChecks: !!v["skip-core-checks"],
  };
}

async function run(v: ParsedFlags, args: string[]) {
  const settings = await config(v);
  const {output, manifest, baseline} = settings;
  const save = (file: string, value: unknown) => writeFileSync(join(output, file), JSON.stringify(value, null, 2) + "\n");
  const prior = baseline ? json(join(baseline, "run.json")) : undefined;
  const issues = [...new Set([...manifest.issues, ...(prior ? changes(manifest, prior.manifest) : [])])];
  if (prior && (prior.mode !== settings.mode || prior.motion !== settings.motion || prior.target !== settings.target))
    throw new Error("Baseline must use the same mode, motion and target");
  const metadata = {
    revision: git("rev-parse", "HEAD"),
    dirty: !!git("status", "--porcelain"),
    page: provenance(settings.reference),
    clock: FIXED_TIME,
    fixtureHash: digest(readFileSync(join(ROOT, "tests/fixtures/fleet-tool-cases.json"))),
    args,
    bun: Bun.version,
  };
  save("run.json", {...settings, ...metadata, locale: "en-US", timezone: "UTC", scale: 1, mask: [], pixelTolerance: 0});
  mkdirSync(join(output, "images"));
  const journal = join(output, "observations.jsonl");
  writeFileSync(journal, "");
  console.log("AFT UI Audit", settings.mode, settings.selected.length, "routes", output);
  const test = await Bun.spawn(
    ["bunx", "--bun", "playwright", "test", "--config", join(import.meta.dirname, "playwright.config.ts")],
    {
      cwd: APP,
      env: {...process.env, AFT_UI_AUDIT_DIR: output, PRISM_DIR: output},
      stdout: "inherit",
      stderr: "inherit",
    },
  ).exited;
  if (test) issues.push("Browser runner did not complete. See Playwright output.");
  const results = readFileSync(journal, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line) as Result);
  const workflowBaseUrl = settings.target ? new URL(settings.target).origin : "http://localhost:3100";
  if (v.workflows && (await workflows(output, workflowBaseUrl)))
    issues.push("Interaction checks failed. Inspect workflow-evidence/tests.json");
  if (prior?.fixtureHash && prior.fixtureHash !== metadata.fixtureHash) issues.push("Tool fixtures changed since baseline");
  const before = baseline ? json(join(baseline, "results.json")) : [];
  const delta = baseline ? differences(before, results) : [];
  if (baseline && delta.some((x) => x.change === "missing")) issues.push("Missing observations since the baseline");
  save("comparison.json", delta);
  save("results.json", results);
  return report(settings, results, issues, delta, metadata);
}

if (import.meta.main) {
  const args = Bun.argv.slice(2);
  const {values: v} = parseArgs({
    args,
    options: {
      fleet: text,
      case: text,
      out: text,
      reference: text,
      baseline: text,
      inventory: flag,
      "reference-only": flag,
      local: flag,
      workspace: text,
      target: text,
      map: text,
      theme: text,
      width: text,
      motion: flag,
      workflows: flag,
      "skip-core-checks": flag,
      help: flag,
    },
  });
  if (v.help) {
    console.log(
      "AFT UI Audit • bun .agents/skills/aft-ui-audit/scripts/run.ts [--workspace ID | --target URL | --local | --inventory | --reference-only] [--map FILE] [--fleet NAME] [--case HASH] [--baseline DIR] [--out DIR] [--theme light|dark] [--width 1440|390|375|320] [--motion] [--reference FILE] [--workflows] [--skip-core-checks]",
    );
    process.exit(0);
  }
  process.exitCode = await run(v, args);
}
