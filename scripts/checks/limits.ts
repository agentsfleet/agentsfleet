// Keeps docs/architecture/config_reference.md equal to the limits in the code.
//
// The source rules `rust-limit` and `ts-limit` make every limit a named constant
// with its row above it, as `// limit: DT01`. This reads those marks and
// writes the page's last column from them: each constant, its value and its file.
// It fails when a mark names no row, a row has no mark, a row's own text shows
// another number than its code holds, or the page is not what the marks write.
//
//   bun scripts/checks/limits.ts          check
//   bun scripts/checks/limits.ts --write  write the page's last column
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

export type Limit = { file: string; line: number; rows: string[]; name: string; value: string };

const ROOT = join(import.meta.dir, "../..");
export const PAGE = "docs/architecture/config_reference.md";
/** Rows whose number lives outside our code: a host's own, or a deploy file's. */
const OUTSIDE = /^(?:EX|DP)/;
const ROW = /^\| ([A-Z]{2}\d{2}) \|/;
const KIB = 1024;
/** Units a bare count must not match in front of (e.g. "64" must not match "64 MiB"). */
const SCALED_UNIT = "(?:KiB|MiB|GiB|KB|MB|GB|ms|s|seconds?|mins?|minutes?|h|hours?|days?|percent|%)\\b";
const NUMERIC_DEPLOY_VALUE = /^\d+(?:\.\d+)?(?:\s*(?:ms|s|m|h|d|k|mb|gb|kb|kib|mib|gib|b))?$/i;
/** Ends a subprocess that hangs; the scan of the whole tree takes seconds. */
const SUBPROCESS_TIMEOUT_MS = 120_000;
const SECONDS: Record<string, number> = { nanos: 1e-9, micros: 1e-6, millis: 1e-3, secs: 1, mins: 60, hours: 3600, days: 86_400 };
/** The marks, and what stands under one: `*-limit-marked` is the source rules' own. */
const MARKED = `
id: rust-limit
language: Rust
rule:
  matches: rust-limit-marked
  any:
    - all: [{ any: [{ kind: const_item }, { kind: static_item }] }, { has: { field: name, pattern: $NAME } }, { has: { field: value, pattern: $VALUE } }]
    - all: [{ kind: field_initializer }, { has: { field: field, pattern: $NAME } }, { has: { field: value, pattern: $VALUE } }]
    - all: [{ kind: field_declaration }, { has: { field: name, pattern: $NAME } }, { follows: { kind: attribute_item, regex: '(?s)^#.garde.*max', pattern: $VALUE, stopBy: { not: { any: [{ kind: line_comment }, { kind: attribute_item }] } } } }]
---
id: ts-limit
language: Tsx
rule:
  kind: lexical_declaration
  matches: ts-limit-marked
  has: { kind: variable_declarator, all: [{ has: { field: name, pattern: $NAME } }, { has: { field: value, pattern: $VALUE } }] }
---
id: rust-mark
language: Rust
rule: { kind: line_comment, regex: '^// (not a )?limit: ' }
---
id: ts-mark
language: Tsx
rule: { kind: comment, regex: '^// (not a )?limit: ' }`;

const cellsOf = (line: string) => line.split(/(?<!\\)\|/).slice(1, -1).map((cell) => cell.trim());
const grouped = (value: number) => value.toLocaleString("en-US", { maximumFractionDigits: 3 });
const where = ({ file, line, name, value }: Limit) => `${file}:${line} ${name} = ${value}`;
const short = (file: string) => file.replace(/^rustd\/(?:crates\/\w+\/)?/, "").replace(/^ui\/packages\/app\//, "app: ");
/** What bounds: a rule without its attribute, and of a schema only its largest size. */
const trimmed = (value: string) => {
  const text = value.replaceAll(/\/\/.*$/gm, "").replaceAll(/\s+/g, " ").replace(/^#\[garde\((.*)\)\]$/, "$1");
  return text.startsWith("z.") ? (/\.max\([^)]*\)/.exec(text)?.[0] ?? text) : text;
};

/** The ways a person writes the number `value` comes to. */
export function spellings(value: string, name = ""): string[] {
  const [, unit = "", inside = ""] = /^(?:\w+::)*Duration::from_(\w+)\(([^()]*)\)$/.exec(value.replace(/^"(\d+)ms"$/, "Duration::from_millis($1)")) ?? [];
  // A rule holds the most it allows; the page's row says that number.
  const product = unit ? inside : (/\bmax(?: = |\()([\d_ *]+)/.exec(value)?.[1] ?? value);
  if (!/^[\d_.]+(?: ?\* ?[\d_.]+)*$/.test(product.trim())) return [];
  const amount = product.split("*").reduce((total, part) => total * Number(part.replaceAll("_", "")), 1) * (unit ? (SECONDS[unit] ?? Number.NaN) : 1);
  const of = (size: number, ...units: string[]) => units.flatMap((u) => [`${grouped(amount / size)} ${u}`, `${grouped(amount / size)}-${u}`]);
  /** `count` of the amount's own units make one second. */
  const time = (count: number) =>
    [...of(0.001 * count, "ms"), ...of(count, "s", "second"), ...of(60 * count, "min", "minute"), ...of(3600 * count, "h", "hour"), ...of(86_400 * count, "day")];
  if (unit) return time(1);
  const byName = [
    .../(?:^|_)days?$/i.test(name) ? of(1, "day") : [],
    .../(?:^|_)hours?$/i.test(name) ? of(1, "h", "hour") : [],
    .../(?:^|_)(?:mins?|minutes?)$/i.test(name) ? of(1, "min", "minute") : [],
    .../(?:^|_)(?:percent|pct)$/i.test(name) ? [`${grouped(amount)} percent`, `${grouped(amount)}%`] : [],
    .../(?:^|_)kib$/i.test(name) ? of(1, "KiB") : [],
    .../(?:^|_)mib$/i.test(name) ? of(1, "MiB") : [],
    .../(?:^|_)gib$/i.test(name) ? of(1, "GiB") : [],
  ];
  return [grouped(amount), String(amount), `${grouped(amount * 100)} percent`, ...byName, ...of(KIB, "KiB"), ...of(KIB ** 2, "MiB"), ...of(KIB ** 3, "GiB"), ...time(1), ...time(1000)];
}

/** The page with the last column of every row written from the marks. */
export function written(page: string, limits: readonly Limit[]): string {
  return page.split("\n").map((line) => {
    const row = ROW.exec(line)?.[1] ?? "";
    const held = Map.groupBy(OUTSIDE.test(row) ? [] : limits.filter(({ rows }) => rows.includes(row)), ({ file }) => file);
    if (held.size === 0) return line;
    const source = [...held].map(([file, all]) => `${all.map(({ name, value }) => `\`${name}\` = \`${value.replaceAll("|", "\\|")}\``).join(", ")} in \`${short(file)}\``);
    return `| ${[...cellsOf(line).slice(0, -1), source.join("<br>")].join(" | ")} |`;
  }).join("\n");
}

/** What the page and the marks disagree about, one sentence each. */
export function disagreements(limits: readonly Limit[], page: string): string[] {
  const rows = new Map(page.split("\n").flatMap((line) => { const [, row] = ROW.exec(line) ?? []; return row ? [[row, line] as const] : []; }));
  const wrong = limits.flatMap((limit) => limit.rows.filter((row) => !rows.has(row)).map((row) => `${where(limit)}: the page has no row ${row}`));
  for (const [row, line] of rows) {
    if (OUTSIDE.test(row)) continue;
    const held = limits.filter((limit) => limit.rows.includes(row));
    if (held.length === 0) wrong.push(`row ${row}: no number in the code is marked with it`);
    const told = cellsOf(line).slice(1, -1).join(" ");
    const shows = (spelling: string) => {
      const bare = /^[\d,.]+$/.test(spelling);
      const after = bare ? `(?!\\d|[.,]\\d|[\\s-]*${SCALED_UNIT})` : "(?!\\d|[.,]\\d)";
      return new RegExp(`(?<![\\d.,])${spelling.replaceAll(".", "\\.")}${after}`).test(told);
    };
    for (const limit of held) {
      const spelled = spellings(limit.value, limit.name);
      if (spelled.length > 0 && !spelled.some(shows)) wrong.push(`row ${row} does not say ${where(limit)}`);
    }
  }
  return wrong;
}

type Match = { ruleId: string; file: string; text: string; range: { start: { line: number } }; metaVariables?: { single: Record<string, { text: string }> } };

/** Every marked limit, and one sentence for each mark that stands above nothing the engine knows. */
export function marked(root: string): { limits: Limit[]; stray: string[] } {
  const engine = [join(ROOT, "node_modules/.bin/ast-grep"), "scan", "-c", join(ROOT, "sgconfig.yml"), "--inline-rules", MARKED, "--json"];
  const matches: Match[] = JSON.parse(printed([...engine, "rustd", "ui/packages/app", "cli/src"], root));
  const [marks = [], under = []] = [true, false].map((mark) =>
    matches.filter(({ ruleId }) => ruleId.endsWith("-mark") === mark).toSorted((a, b) => a.file.localeCompare(b.file) || a.range.start.line - b.range.start.line));
  const used = new Set<Match>();
  const limits = under.flatMap(({ file, range, metaVariables }) => {
    // The rule found a mark above, so the last one before this line is it.
    const mark = marks.findLast((one) => one.file === file && one.range.start.line < range.start.line);
    const { NAME, VALUE } = metaVariables?.single ?? {};
    if (!mark || !NAME || !VALUE || !mark.text.startsWith("// limit: ")) return [];
    used.add(mark);
    return [{ file, line: range.start.line + 1, rows: mark.text.replace("// limit: ", "").trim().split(", "), name: NAME.text, value: trimmed(VALUE.text) }];
  });
  const stray = marks.filter((mark) => mark.text.startsWith("// limit: ") && !used.has(mark));
  return { limits, stray: stray.map(({ file, range }) => `${file}:${range.start.line + 1}: this mark stands above no constant, rule or default`) };
}

/** SQL and deploy files, which the rule engine has no grammar for. */
export function unmarkedText(file: string, source: string, page: string): string[] {
  const lines = source.split("\n");
  if (file.endsWith(".toml") || file.endsWith(".yml") || file.endsWith(".yaml")) {
    return structuredDeployIssues(file, source, lines, page);
  }
  return lines.flatMap((line, at) => {
    const sql = file.endsWith(".sql") && /\bLIMIT (?:[3-9]|\d{2,})\b|(?:<|<=) \d{2,}|interval '(?!1 millisecond)\d[^']*'/i.test(line.replace(/--.*/, ""));
    const key = deployLineKey(file, line);
    const known = /^\s*(?:--|#) (?:limit: |not a limit: )/.test(lines[at - 1] ?? "") || (key !== "" && isKnownDeployKey(key, page));
    return (sql || key) && !known ? [`${file}:${at + 1} ${line.trim()}: say which row it is above it, or \`not a limit: <why>\``] : [];
  });
}

/** Tenant routes whose handler parses a `TEXT_MAX_CHARS` payload without `TEXT_BODY_BYTES_MAX`. */
export function uncheckedTextRoutes(root: string): string[] {
  const routesFile = join(root, "rustd/crates/daemon/afd_api_tenant/src/lib.rs");
  const handlerDir = join(root, "rustd/crates/daemon/afd_api_tenant/src/handler");
  if (!existsSync(routesFile)) return [`${routesFile}: tenant routes file is missing`];
  if (!existsSync(handlerDir)) return [`${handlerDir}: tenant handlers directory is missing`];
  const { capped, missing } = textCappedStructs(root);
  const { paths, errors } = routePaths(root);
  const wrong = [...missing, ...errors];
  if (capped.size === 0) wrong.push("uncheckedTextRoutes: found zero TEXT_MAX_CHARS payload types");
  if (paths.size === 0) wrong.push("uncheckedTextRoutes: found zero route path templates");
  const pathBodies = handlerRequestBodies(handlerDir, capped);
  const src = readFileSync(routesFile, "utf8");
  const helpers = new Map<string, string>();
  for (const m of src.matchAll(/fn\s+(\w+)<[^>]*>\([^)]*\)\s*->\s*MethodRouter[\s\S]*?\n\}/g)) helpers.set(m[1] ?? "", m[0]);
  for (const m of src.matchAll(/^\s*((?:Tenant|Workspace|Fleet|App)Route::\w+)\s*=>\s*([\s\S]*?)(?=\n\s*(?:(?:Tenant|Workspace|Fleet|App)Route::\w+\s*=>|\}))/gm)) {
    const route = m[1] ?? "";
    const expanded = (m[2] ?? "").replace(/\b(\w+)\(\)/g, (all, fn: string) => helpers.get(fn) ?? all);
    if (/\bTEXT_BODY_BYTES_MAX\b|DefaultBodyLimit::disable\(\)/.test(expanded)) continue;
    const types = pathBodies.get(paths.get(route) ?? "");
    if (types) wrong.push(`${route} handles ${types.join(", ")} (TEXT_MAX_CHARS) without reading(..., TEXT_BODY_BYTES_MAX)`);
  }
  return wrong;
}

function isKnownDeployKey(key: string, page: string): boolean {
  return /port$/i.test(key) || new RegExp(`[\` ]${key}\``).test(page);
}

function collectNumericKeys(node: unknown, out: Array<[string, string]>): void {
  if (Array.isArray(node)) { for (const item of node) collectNumericKeys(item, out); return; }
  if (node === null || typeof node !== "object") return;
  for (const [key, val] of Object.entries(node)) {
    if (typeof val === "number") out.push([key, String(val)]);
    else if (typeof val === "string" && NUMERIC_DEPLOY_VALUE.test(val.trim())) out.push([key, val.trim()]);
    else collectNumericKeys(val, out);
  }
}

function structuredDeployIssues(file: string, source: string, lines: readonly string[], page: string): string[] {
  const pairs: Array<[string, string]> = [];
  collectNumericKeys(file.endsWith(".toml") ? Bun.TOML.parse(source) : Bun.YAML.parse(source), pairs);
  const seen = new Set<string>();
  const issues: string[] = [];
  for (const [key, val] of pairs) {
    if (isKnownDeployKey(key, page) || seen.has(`${key}=${val}`)) continue;
    seen.add(`${key}=${val}`);
    const keyRe = new RegExp(`(?:^|[,{\\s])${key.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*[:=]`);
    const at = lines.findIndex((line, i) => keyRe.test(line) && !/^\s*(?:--|#) (?:limit: |not a limit: )/.test(lines[i - 1] ?? ""));
    if (at === -1 && lines.some((line) => keyRe.test(line))) continue;
    issues.push(`${file}:${at >= 0 ? at + 1 : 1} ${at >= 0 ? (lines[at] ?? "").trim() : `${key}: ${val}`}: say which row it is above it, or \`not a limit: <why>\``);
  }
  return issues;
}

function deployLineKey(file: string, line: string): string {
  if (file.endsWith(".conf")) return /^\s*([A-Za-z_][\w-]*):\s*"?\d[\w.]*"?\s*(?:#.*)?$/.exec(line)?.[1] ?? "";
  if (file.endsWith(".service")) {
    const key = /^\s*([A-Z][A-Za-z0-9]+)="?\d[\w.]*"?\s*(?:#.*)?$/.exec(line)?.[1] ?? "";
    return /(?:Mode|ExitStatus)$/.test(key) ? "" : key;
  }
  return "";
}

function rustFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (!/(?:^tests$|_tests$|^test_util$)/.test(entry.name)) out.push(...rustFiles(full));
    } else if (entry.name.endsWith(".rs") && !/(?:^tests?\.rs$|_tests?\.rs$)/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

function textCappedStructs(root: string): { capped: Set<string>; missing: string[] } {
  const dirs = [
    "rustd/crates/daemon/afd_api_wire/src",
    "rustd/crates/daemon/afd_cron/src",
    "rustd/crates/daemon/afd_vault/src",
    "rustd/crates/protocol/af_wire/src",
    "rustd/crates/daemon/afd_api_tenant/src",
  ];
  const structs = new Map<string, string>();
  const missing: string[] = [];
  for (const dir of dirs) {
    const full = join(root, dir);
    if (!existsSync(full)) { missing.push(`${full}: expected Rust source directory is missing`); continue; }
    for (const file of rustFiles(full)) {
      const src = readFileSync(file, "utf8");
      const re = /((?:#\[[^\n]*\]\s*)*)pub(?:\([^)]*\))?\s+(?:struct|enum)\s+(\w+)[^{;]*\{([\s\S]*?)^\}/gm;
      for (const m of src.matchAll(re)) {
        if (!/\bIntoParams\b/.test(m[1] ?? "")) structs.set(m[2] ?? "", m[3] ?? "");
      }
    }
  }
  const capped = new Set<string>();
  for (const [name, body] of structs) if (/\b(?:TEXT_MAX_CHARS|MAX_DATA_BYTES)\b/.test(body)) capped.add(name);
  for (let changed = true; changed; ) {
    changed = false;
    for (const [name, body] of structs) {
      if (!capped.has(name) && body.includes("dive") && [...capped].some((c) => new RegExp(`\\b${c}\\b`).test(body))) {
        capped.add(name);
        changed = true;
      }
    }
  }
  return { capped, missing };
}

function handlerRequestBodies(handlerDir: string, capped: ReadonlySet<string>): Map<string, string[]> {
  const pathBodies = new Map<string, string[]>();
  for (const file of rustFiles(handlerDir)) {
    const src = readFileSync(file, "utf8");
    for (const m of src.matchAll(/utoipa::path\(([\s\S]*?)\)\)\]/g)) {
      const attr = m[1] ?? "";
      const path = /\bpath\s*=\s*"([^"]+)"/.exec(attr)?.[1];
      const bodyBlock = /\brequest_body\s*(?:=\s*([^,)]+(?:\([^)]*\))?)|\(([\s\S]*?)\),\s*responses\b)/.exec(attr);
      const bodyText = bodyBlock?.[1] ?? bodyBlock?.[2] ?? "";
      if (!path || !bodyText) continue;
      const hits = [...capped].filter((t) => new RegExp(`\\b${t}\\b`).test(bodyText));
      if (hits.length > 0) pathBodies.set(path, [...new Set([...(pathBodies.get(path) ?? []), ...hits])]);
    }
  }
  return pathBodies;
}

function routePaths(root: string): { paths: Map<string, string>; errors: string[] } {
  const prefixes: Record<string, string> = {
    tenant_path: "/v1/tenants/me",
    workspace_path: "/v1/workspaces/{workspace_id}",
    fleet_path: "/v1/workspaces/{workspace_id}/fleets/{fleet_id}",
  };
  const files: [string, string][] = [["TenantRoute", "tenant.rs"], ["WorkspaceRoute", "workspace.rs"], ["FleetRoute", "fleet.rs"], ["AppRoute", "app.rs"]];
  const paths = new Map<string, string>();
  const errors: string[] = [];
  for (const [family, file] of files) {
    const full = join(root, "rustd/crates/daemon/afd_http/src/route", file);
    if (!existsSync(full)) { errors.push(`${full}: route definition file is missing`); continue; }
    const src = readFileSync(full, "utf8");
    const re = /Self::(\w+)\s*=>\s*\{?\s*(?:\(\s*(?:Guard::\w+,\s*)?)?(?:(tenant_path|workspace_path|fleet_path)!\("([^"]*)"\)|"(\/v1\/[^"]*)")/g;
    for (const m of src.matchAll(re)) {
      const path = m[2] ? `${prefixes[m[2]]}${m[3] ?? ""}` : (m[4] ?? "");
      if (path) paths.set(`${family}::${m[1]}`, path);
    }
    const allBlock = /pub const ALL:\s*&'static \[Self\]\s*=\s*&\[([\s\S]*?)\];/.exec(src)?.[1] ?? "";
    for (const v of allBlock.matchAll(/Self::(\w+)/g)) {
      const key = `${family}::${v[1]}`;
      if (!paths.has(key)) errors.push(`${full}: could not resolve HTTP path template for ${key}`);
    }
  }
  return { paths, errors };
}

/** What `command` printed in `cwd`; a failed one throws its own error text. */
function printed(command: string[], cwd: string): string {
  const { exitCode, signalCode, stdout, stderr } = Bun.spawnSync(command, { cwd, timeout: SUBPROCESS_TIMEOUT_MS });
  if (exitCode !== 0) throw new Error(`${command.slice(0, 2).join(" ")} ended with ${signalCode ?? exitCode}: ${stderr.toString().trim()}`);
  return stdout.toString();
}

async function main(): Promise<number> {
  const page = readFileSync(join(ROOT, PAGE), "utf8");
  const { limits, stray } = marked(ROOT);
  const texts = printed([
    "git", "ls-files", "-z", "rustd/**.sql", "deploy/fly/**.toml", "deploy/fly/*/config.yml",
    "deploy/baremetal/**.toml", "deploy/baremetal/otelcol-runner.yml", "deploy/baremetal/otelcol-runner.service",
    "deploy/baremetal/agentsfleet-runner.service", "deploy/self-host/**",
  ], ROOT).split("\0").filter(Boolean);
  const wanted = written(page, limits);
  const wrong = [
    ...stray,
    ...texts.flatMap((file) => unmarkedText(file, readFileSync(join(ROOT, file), "utf8"), page)),
    ...uncheckedTextRoutes(ROOT),
    ...disagreements(limits, wanted),
  ];
  if (process.argv.includes("--write")) await Bun.write(join(ROOT, PAGE), wanted);
  else if (wanted !== page) wrong.push(`${PAGE} is not what the marks write: run \`bun scripts/checks/limits.ts --write\``);
  for (const line of wrong) console.error(`✗ ${line}`);
  console.log(wrong.length > 0 ? `\n${wrong.length} to settle` : `✓ [limits] ${limits.length} limits, each in its row of ${PAGE}`);
  return wrong.length > 0 ? 1 : 0;
}

if (import.meta.main) process.exit(await main());
