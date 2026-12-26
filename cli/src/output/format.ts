// Tabular + structured-text rendering. Width-aware (reads
// process.stdout.columns at call time, defaults to 100). Section titles
// and table headers are intentionally non-pulse — they're not live
// signals, they're chrome.

import { instantMs, isInstant } from "../lib/instant.ts";
import { palette, type StyleOpts, type Token } from "./palette.ts";

const COLUMN_GAP = "  ";

/**
 * What a rendered cell shows when there is no value.
 *
 * One declaration. This glyph was declared thirteen times across nine names —
 * `LITERAL`, `DASH`, `LITERAL_DASH`, `EMPTY_CELL`, `EMPTY_REQUIREMENT`,
 * `WAITING_UNKNOWN`, `NO_DISPLAY_NAME`, `UNPRICED` — because RULE UFS asks each
 * file to name a repeated literal and nothing asks whether the file next door
 * already named it. Nine names for one glyph is nine chances for the tables to
 * stop agreeing about what "nothing" looks like.
 */
export const EMPTY_CELL = "—" as const;

/** A cell's text, or [`EMPTY_CELL`] when there is nothing to show. */
export const cell = (value: string | null | undefined): string =>
  value !== null && value !== undefined && value.length > 0 ? value : EMPTY_CELL;

/** An instant exactly as the daemon wrote it, or `missing` for anything that is
 *  not one — never a thrown RangeError that would take the whole command down. */
export const instantCell = (value: unknown, missing: string = EMPTY_CELL): string =>
  isInstant(value) ? value : missing;

const MS_PER_SECOND = 1_000;
const SECONDS_PER_MINUTE = 60;
const MINUTES_PER_HOUR = 60;
const HOURS_PER_DAY = 24;
const DAYS_PER_YEAR = 365;
const SECONDS_PER_HOUR = SECONDS_PER_MINUTE * MINUTES_PER_HOUR;
const SECONDS_PER_DAY = SECONDS_PER_HOUR * HOURS_PER_DAY;
const SECONDS_PER_YEAR = SECONDS_PER_DAY * DAYS_PER_YEAR;

/** The coarse unit an age is reported in, one letter each. */
const AGE_UNIT = {
  second: "s", minute: "m", hour: "h", day: "d", year: "y",
} as const;

/**
 * How long ago an instant was, in the coarsest unit that still reads true.
 *
 * It renders [`EMPTY_CELL`] rather than a number whenever it cannot know: a
 * missing value or one that is not an instant, and an instant in the future —
 * which is clock disagreement between this machine and the server, not an age.
 * A table that printed `-1m` there would be stating something no one measured.
 */
export function ago(createdAt: unknown, nowMs: number = Date.now()): string {
  const createdAtMs = instantMs(createdAt);
  if (createdAtMs === null) return EMPTY_CELL;
  const elapsed = Math.floor((nowMs - createdAtMs) / MS_PER_SECOND);
  if (elapsed < 0) return EMPTY_CELL;
  if (elapsed < SECONDS_PER_MINUTE) return `${elapsed}${AGE_UNIT.second}`;
  if (elapsed < SECONDS_PER_HOUR)
    return `${Math.floor(elapsed / SECONDS_PER_MINUTE)}${AGE_UNIT.minute}`;
  if (elapsed < SECONDS_PER_DAY)
    return `${Math.floor(elapsed / SECONDS_PER_HOUR)}${AGE_UNIT.hour}`;
  if (elapsed < SECONDS_PER_YEAR)
    return `${Math.floor(elapsed / SECONDS_PER_DAY)}${AGE_UNIT.day}`;
  return `${Math.floor(elapsed / SECONDS_PER_YEAR)}${AGE_UNIT.year}`;
}

/** The row field an age reads from, and the header it renders under. */
export const AGE_KEY = "created_at" as const;
const AGE_LABEL = "AGO" as const;
const AGE_COLUMN_IS_APPENDED =
  "the age column is appended by entityColumns — a domain column cannot claim it";

/**
 * A record's name, identifier, domain fields and age. Terminal displays
 * lead with the name and domain fields when the record has a name.
 *
 * The groups are separate fields rather than one array because that is what
 * removes the choice: a caller has no position to place, so thirteen tables
 * cannot drift into six orders the way they did when each owned its own column
 * list. The age column is appended here, so a table cannot omit it by being
 * edited.
 */
export interface EntityTableSpec {
  /** Absent only where the entity genuinely has none — a schedule, say. */
  readonly name?: TableColumn;
  readonly id?: Omit<TableColumn, "label">;
  readonly domain: ReadonlyArray<TableColumn>;
  /**
   * The row field the age reads, where it is not [`AGE_KEY`].
   *
   * `null` declares that this entity HAS no age — a catalogue the server
   * publishes rather than something a workspace made. Declared rather than
   * inferred from the rows, so the column set cannot change between pages,
   * and so a table that quietly stopped carrying timestamps reads as the
   * defect it is instead of silently losing its column.
   */
  readonly ageKey?: string | null;
}

// not a limit: it only chooses a table layout
const NARROW_THRESHOLD = 80;
const HORIZONTAL_RULE = "─";
const TERMINAL_CONTROL_CHARACTERS = /[\u0000-\u001f\u007f-\u009f]/gu;
const BIDIRECTIONAL_CONTROL_CHARACTERS =
  /[\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/gu;

function safeCell(value: unknown): string {
  return String(value ?? "")
    .replace(TERMINAL_CONTROL_CHARACTERS, " ")
    .replace(BIDIRECTIONAL_CONTROL_CHARACTERS, " ");
}

export interface FormatOpts extends StyleOpts {
  readonly widthHint?: number;
}

export interface TableColumn {
  readonly key: string;
  readonly label: string;
  readonly align?: typeof ALIGN_LEFT | typeof ALIGN_RIGHT;
  readonly tones?: ValueTones;
  readonly emphasis?: "bold" | "subtle" | "italic";
}

export type ValueTones = Readonly<Record<string, Token>>;
export type FieldTones = Readonly<Record<string, ValueTones>>;

/** Shared by table and detail status fields. Unmapped states use normal text. */
export const STATUS_TONES = {
  online: "success",
  offline: "error",
  connected: "success",
  Ready: "success",
  Selected: "success",
  Default: "success",
} as const satisfies ValueTones;

export type TableRow = Record<string, unknown>;
export type KeyValueRows =
  Record<string, unknown> | ReadonlyArray<readonly [string, unknown]>;

function resolveWidth(opts: FormatOpts = {}): number {
  if (opts.widthHint !== undefined && Number.isFinite(opts.widthHint))
    return opts.widthHint;
  const cols =
    process.stdout && (process.stdout as { columns?: number }).columns;
  return Number.isFinite(cols) && cols !== undefined && cols > 0 ? cols : 100;
}

function isAllNumeric(values: ReadonlyArray<unknown>): boolean {
  if (values.length === 0) return false;
  return values.every(
    (v) => v !== "" && v != null && Number.isFinite(Number(v)),
  );
}

// Section titles render in bold default text — they're chrome, not
// live signals. Pulse is reserved for the version dot and live-glyph dots.
export function formatSection(title: string, opts?: FormatOpts): string {
  const label = safeCell(title);
  const head = palette.bold(label, opts);
  const rule = palette.subtle(HORIZONTAL_RULE.repeat(Bun.stringWidth(label)), opts);
  return `\n${head}\n${rule}\n`;
}

// EVIDENCE label in evidence-amber, source ref in default text, "— "<quote>""
// in muted-grey. Mockup C reference:
//   EVIDENCE cd_logs:281–294 — "npm ERR! ENOSPC: no space left on device"
export function formatEvidence(
  ref: string,
  quote: string,
  opts?: FormatOpts,
): string {
  const label = palette.evidence("EVIDENCE", opts);
  const source = palette.text(ref);
  const quoted = palette.muted(`— "${quote}"`, opts);
  return `${label} ${source} ${quoted}`;
}

export function formatKeyValue(rows: KeyValueRows, opts?: FormatOpts, tones?: FieldTones): string {
  const entries: ReadonlyArray<readonly [string, unknown]> = Array.isArray(rows)
    ? (rows as ReadonlyArray<readonly [string, unknown]>)
    : Object.entries(rows as Record<string, unknown>);
  if (entries.length === 0) return "";
  const width = Math.max(...entries.map(([k]) => Bun.stringWidth(safeCell(k))), 0);
  const sep = palette.subtle("  ·  ", opts);
  const lines = entries.map(([key, value]) => {
    const label = palette.subtle(padCell(safeCell(key), width), opts);
    return `  ${label}${sep}${paintValue(safeCell(value), tones?.[key], opts)}`;
  });
  return `${lines.join(LITERAL)}\n`;
}

function padCell(value: string, width: number): string {
  return value + " ".repeat(width - Bun.stringWidth(value));
}

function renderHeader(
  columns: ReadonlyArray<TableColumn>,
  widths: ReadonlyArray<number>,
  opts: FormatOpts | undefined,
): string {
  const cells = columns
    .map((c, i) => padCell(c.label, widths[i] ?? 0))
    .join(COLUMN_GAP);
  // Table headers are chrome, not currency — bold default, not pulse.
  return palette.bold(cells, opts);
}

function renderRule(
  widths: ReadonlyArray<number>,
  opts: FormatOpts | undefined,
): string {
  const rule = widths.map((w) => HORIZONTAL_RULE.repeat(w)).join(COLUMN_GAP);
  return palette.subtle(rule, opts);
}

function renderRow(
  columns: ReadonlyArray<TableColumn>,
  widths: ReadonlyArray<number>,
  row: TableRow,
  alignments: ReadonlyArray<typeof ALIGN_LEFT | typeof ALIGN_RIGHT>,
  opts: FormatOpts | undefined,
): string {
  return columns
    .map((c, i) => {
      const value = safeCell(row[c.key]);
      const styled = paintValue(value, c.tones, opts, c.emphasis);
      const padding = " ".repeat((widths[i] ?? 0) - Bun.stringWidth(value));
      return alignments[i] === ALIGN_RIGHT
        ? padding + styled
        : styled + padding;
    })
    .join(COLUMN_GAP);
}

function renderHorizontal(
  columns: ReadonlyArray<TableColumn>,
  rows: ReadonlyArray<TableRow>,
  widths: ReadonlyArray<number>,
  opts: FormatOpts | undefined,
): string {
  const alignments: Array<typeof ALIGN_LEFT | typeof ALIGN_RIGHT> = columns.map(
    (c) => {
      if (c.align) return c.align;
      return isAllNumeric(rows.map((r) => r[c.key] ?? ""))
        ? ALIGN_RIGHT
        : ALIGN_LEFT;
    },
  );
  const lines = [renderHeader(columns, widths, opts), renderRule(widths, opts)];
  for (const row of rows)
    lines.push(renderRow(columns, widths, row, alignments, opts));
  return `${lines.join(LITERAL)}\n`;
}

// Narrow terminals and tables that exceed the available width use one
// label/value block per record, with a blank line between records.
function renderVertical(
  columns: ReadonlyArray<TableColumn>,
  rows: ReadonlyArray<TableRow>,
  opts: FormatOpts | undefined,
): string {
  const labelWidth = Math.max(...columns.map((c) => Bun.stringWidth(c.label)));
  const blocks = rows.map((row) => {
    const lines = columns.map((c) => {
      const label = palette.subtle(padCell(c.label, labelWidth), opts);
      const value = paintValue(safeCell(row[c.key]), c.tones, opts, c.emphasis);
      return `  ${label}  ${value}`;
    });
    return lines.join(LITERAL);
  });
  return `${blocks.join("\n\n")}\n`;
}

export function formatTable(
  columns: ReadonlyArray<TableColumn>,
  rows: ReadonlyArray<TableRow>,
  opts?: FormatOpts,
): string {
  if (rows.length === 0) return `${palette.subtle("(none)", opts)}\n`;
  const widths = columns.map((column) => rows.reduce((width, row) =>
    Math.max(width, Bun.stringWidth(safeCell(row[column.key]))), Bun.stringWidth(column.label)));
  const width = resolveWidth(opts);
  const tableWidth = widths.reduce((total, columnWidth) => total + columnWidth, 0)
    + Math.max(0, columns.length - 1) * COLUMN_GAP.length;
  return width < NARROW_THRESHOLD || tableWidth > width
    ? renderVertical(columns, rows, opts)
    : renderHorizontal(columns, rows, widths, opts);
}
export function entityColumns(spec: EntityTableSpec, terminal = false): ReadonlyArray<TableColumn> {
  for (const column of spec.domain)
    if (column.key === AGE_KEY || column.label === AGE_LABEL)
      throw new Error(AGE_COLUMN_IS_APPENDED);
  const id: TableColumn[] = spec.id === undefined ? [] :
    [{...spec.id, label: "ID", emphasis: spec.name === undefined ? "bold" : "subtle"}];
  const name: TableColumn[] = spec.name === undefined ? [] : [{...spec.name, emphasis: "bold"}];
  const fields = [...name, ...spec.domain];
  const ordered = terminal && name.length > 0 ? [...fields, ...id] : [...id, ...fields];
  return spec.ageKey === null ? ordered : [...ordered, {key: AGE_KEY, label: AGE_LABEL, emphasis: "italic"}];
}

function paintValue(value: string, tones: ValueTones | undefined, opts: FormatOpts | undefined, emphasis?: TableColumn["emphasis"]): string {
  const tone = tones && Object.hasOwn(tones, value) ? tones[value] : undefined;
  if (tone) return palette.bold(palette[tone](value, opts), opts);
  return emphasis ? palette[emphasis](value, opts) : value;
}

/** [`formatTable`] over [`entityColumns`], with the age rendered per row. */
export function entityTable(
  spec: EntityTableSpec,
  rows: ReadonlyArray<TableRow>,
  opts?: FormatOpts,
): string {
  const terminal = opts?.stream?.isTTY === true;
  const source = spec.ageKey ?? AGE_KEY;
  const aged = spec.ageKey === null ? rows : rows.map((row) => ({ ...row, [AGE_KEY]: ago(row[source]) }));
  const table = formatTable(entityColumns(spec, terminal), aged, opts);
  return terminal && rows.length > 0 ? `${palette.italic(`${rows.length} shown`, opts)}\n\n${table}` : table;
}

const LITERAL = "\n" as const;
const ALIGN_LEFT = "left" as const;
const ALIGN_RIGHT = "right" as const;
