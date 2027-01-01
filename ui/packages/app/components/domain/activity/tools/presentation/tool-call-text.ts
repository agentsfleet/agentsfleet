import type { JsonValue, ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { truncate } from "@/lib/utils";

// The text a tool cell draws from a call's arguments and output, read the way
// the runner wrote it: argument strings it may have cut short, sandbox paths, lines, and terminal output. Split out of `tool-call-copy` so
// every copy map shares one reading.

/** Where the runner cut a text short, it says so with this: at the end of an
 * argument or an output's first lines, at the start of its last lines
 * (`afr_agent::trace`). How much it keeps is its own business. */
export const CLIP_MARK = "…";
const WORKSPACE_ROOT = "/workspace/";
const PATH_ARG = "path";
const LINE_BREAK = /\r?\n/;
// Terminal control sequences a command's output carries: CSI (colour, cursor);
// the string sequences OSC (titles, links), DCS, APC and PM, ended by BEL or
// ST, or by the line when the output was cut inside one; and every other
// escape, its intermediates first (charset `ESC ( B`, cursor save `ESC 7`).
const TERMINAL_CONTROL = /\u001B\[[0-?]*[ -/]*[@-~]|\u001B[\]PX^_][^\u0007\u001B\n]*(?:\u0007|\u001B\\)?|\u001B[ -/]*[0-~]/g;
const CARRIAGE_RETURN = "\r";
// A line ending in a return leaves its text on screen; only text after one overwrites.
const TRAILING_RETURNS = /\r+$/;
// not a limit: one-line row preview only; opening the call shows its whole arguments
const COMPACT_ARGS_MAX_CHARS = 120;

/** Whether the runner cut this argument, or an output's first lines, short. */
export function isClipped(text: string): boolean {
  return text.endsWith(CLIP_MARK);
}

/** A required input can be omitted entirely, or clipped inside a nested edit. */
export function incompleteInput(value: JsonValue | undefined): boolean {
  if (value === undefined) return true;
  if (typeof value === "string") return isClipped(value);
  return value !== null && typeof value === "object" && Object.values(value).some(incompleteInput);
}

/** A sandbox path as the operator reads it: relative to the workspace. */
export function workspacePath(path: string): string {
  return path.startsWith(WORKSPACE_ROOT) ? path.slice(WORKSPACE_ROOT.length) : path;
}

/** The text's lines, a final line break ending the last one. */
export function linesOf(text: string): string[] {
  const lines = text.split(LINE_BREAK);
  if (lines.at(-1) === "") lines.pop();
  return lines;
}

/** Output as a terminal would have shown it: control sequences dropped, and a
 * line a carriage return overwrote (a progress bar) left at its last state. */
export function outputLines(text: string): string[] {
  return linesOf(text.replace(TERMINAL_CONTROL, "")).map(lastState);
}

function lastState(line: string): string {
  const shown = line.replace(TRAILING_RETURNS, "");
  return shown.slice(shown.lastIndexOf(CARRIAGE_RETURN) + 1);
}

/** A string argument, or undefined when it is absent or not a string. */
export function stringArg(args: ToolArgs | undefined, key: string): string | undefined {
  const value: JsonValue | undefined = args?.[key];
  return typeof value === "string" ? value : undefined;
}

/** The first of several spellings a runner may use for one argument. */
export function firstString(args: ToolArgs | undefined, keys: readonly string[]): string | undefined {
  for (const key of keys) {
    const value = stringArg(args, key);
    if (value !== undefined) return value;
  }
  return undefined;
}

/** A string or a number argument, as text: ids arrive as either. */
export function scalarArg(args: ToolArgs | undefined, key: string): string | undefined {
  const value: JsonValue | undefined = args?.[key];
  return typeof value === "string" || typeof value === "number" ? String(value) : undefined;
}

/** Some supported browsers have the URL constructor but lack URL.parse. */
export function parseAbsoluteUrl(raw: string): URL | null {
  try {
    return new URL(raw);
  } catch {
    return null;
  }
}

/** A URL argument and the page it names, the cut mark kept only when the cut fell in its path. */
export function urlArg(raw: string): {url: URL; page: string} | null {
  const cut = isClipped(raw);
  const url = parseAbsoluteUrl(cut ? raw.slice(0, -CLIP_MARK.length) : raw);
  return url && {url, page: `${url.origin}${url.pathname}${cut && !url.search && !url.hash ? CLIP_MARK : ""}`};
}

/** The path a call names, relative to the workspace. */
export function pathArg(args: ToolArgs | undefined): string {
  return workspacePath(stringArg(args, PATH_ARG) ?? "");
}

/** A text argument's first line, marked when there is more. */
export function firstLine(text: string): string {
  const [first = ""] = linesOf(text);
  return first.length < text.trimEnd().length ? `${first}${CLIP_MARK}` : first;
}

/** Arguments as they came, compact and bounded: `name(arguments)`. */
export function compactArgs(args: ToolArgs): string {
  return `(${truncate(JSON.stringify(args), COMPACT_ARGS_MAX_CHARS)})`;
}
