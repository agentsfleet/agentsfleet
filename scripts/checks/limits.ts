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
import { readFileSync } from "node:fs";
import { join } from "node:path";

export type Limit = { file: string; line: number; rows: string[]; name: string; value: string };

const ROOT = join(import.meta.dir, "../..");
export const PAGE = "docs/architecture/config_reference.md";
/** Rows whose number lives outside our code: a host's own, or a deploy file's. */
const OUTSIDE = /^(?:EX|DP)/;
const ROW = /^\| ([A-Z]{2}\d{2}) \|/;
const KIB = 1024;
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
export function spellings(value: string): string[] {
  const [, unit = "", inside = ""] = /^(?:\w+::)*Duration::from_(\w+)\(([^()]*)\)$/.exec(value.replace(/^"(\d+)ms"$/, "Duration::from_millis($1)")) ?? [];
  // A rule holds the most it allows; the page's row says that number.
  const product = unit ? inside : (/\bmax(?: = |\()([\d_ *]+)/.exec(value)?.[1] ?? value);
  if (!/^[\d_.]+(?: ?\* ?[\d_.]+)*$/.test(product.trim())) return [];
  const amount = product.split("*").reduce((total, part) => total * Number(part.replaceAll("_", "")), 1) * (unit ? (SECONDS[unit] ?? Number.NaN) : 1);
  const of = (size: number, ...units: string[]) => units.flatMap((name) => [`${grouped(amount / size)} ${name}`, `${grouped(amount / size)}-${name}`]);
  /** `count` of the amount's own units make one second. */
  const time = (count: number) =>
    [...of(0.001 * count, "ms"), ...of(count, "s", "second"), ...of(60 * count, "min", "minute"), ...of(3600 * count, "h", "hour"), ...of(86_400 * count, "day")];
  if (unit) return time(1);
  return [grouped(amount), String(amount), `${grouped(amount * 100)} percent`, ...of(KIB, "KiB"), ...of(KIB ** 2, "MiB"), ...of(KIB ** 3, "GiB"), ...time(1), ...time(1000)];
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
    const shows = (spelling: string) => new RegExp(`(?<![\\d.,])${spelling.replaceAll(".", "\\.")}(?!\\d|[.,]\\d)`).test(told);
    for (const limit of held) {
      const spelled = spellings(limit.value);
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

/** SQL and TOML, which the rule engine has no grammar for. */
export function unmarkedText(file: string, source: string, page: string): string[] {
  const lines = source.split("\n");
  return lines.flatMap((line, at) => {
    const sql = file.endsWith(".sql") && /\bLIMIT (?:[3-9]|\d{2,})\b|(?:<|<=) \d{2,}|interval '(?!1 millisecond)\d[^']*'/i.test(line.replace(/--.*/, ""));
    // A deployed setting is its key's row, which the page already names.
    const [, key = ""] = (file.endsWith(".toml") && /^\s*(\w+)\s*=\s*"?\d[\w.]*"?\s*(?:#.*)?$/.exec(line)) || [];
    const known = /^\s*(?:--|#) (?:limit: |not a limit: )/.test(lines[at - 1] ?? "") || (key !== "" && (/port$/.test(key) || new RegExp(`[\` ]${key}\``).test(page)));
    return (sql || key) && !known ? [`${file}:${at + 1} ${line.trim()}: say which row it is above it, or \`not a limit: <why>\``] : [];
  });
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
  const texts = printed(["git", "ls-files", "-z", "rustd/**.sql", "deploy/fly/**.toml", "deploy/baremetal/**.toml"], ROOT).split("\0").filter(Boolean);
  const wanted = written(page, limits);
  const wrong = [...stray, ...texts.flatMap((file) => unmarkedText(file, readFileSync(join(ROOT, file), "utf8"), page)), ...disagreements(limits, wanted)];
  if (process.argv.includes("--write")) await Bun.write(join(ROOT, PAGE), wanted);
  else if (wanted !== page) wrong.push(`${PAGE} is not what the marks write: run \`bun scripts/checks/limits.ts --write\``);
  for (const line of wrong) console.error(`✗ ${line}`);
  console.log(wrong.length > 0 ? `\n${wrong.length} to settle` : `✓ [limits] ${limits.length} limits, each in its row of ${PAGE}`);
  return wrong.length > 0 ? 1 : 0;
}

if (import.meta.main) process.exit(await main());
