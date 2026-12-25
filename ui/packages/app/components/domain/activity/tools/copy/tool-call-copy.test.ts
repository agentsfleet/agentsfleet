import { describe, expect, it } from "vitest";

import type { ToolArgs } from "@/lib/streaming/fleet-stream-tool-trace";
import { TOOL_CALL_STATUS } from "@/lib/streaming/fleet-stream-tool-trace";
import {
  CELL_STATE,
  EMPTY_OUTPUT,
  OUTPUT_UNAVAILABLE,
  cellDiff,
  cellState,
  fullDiff,
  moreLinesLabel,
  outputPreview,
  toolCopy,
} from "./tool-call-copy";
import { DIFF_ROW } from "../diff/tool-call-diff";
import { ARGS_NOT_RECORDED, TOOL_BODY, TOOL_NAME } from "../presentation/tool-call-shape";
import { CLIP_MARK } from "../presentation/tool-call-text";

const PATH = "/workspace/deploy.yaml";
const SHOWN_PATH = "deploy.yaml";
const URL = "https://api.example.test/v1/health";
const KEY = "deploy_window";
const EIGHT_LINES = "1\n2\n3\n4\n5\n6\n7\n8\n";
const CLIPPED = "cut by the runner…";

function headerOf(name: string, args: ToolArgs | undefined, state: (typeof CELL_STATE)[keyof typeof CELL_STATE]) {
  const copy = toolCopy(name, args);
  return `${(state === CELL_STATE.INTERRUPTED ? "Interrupted" : state === CELL_STATE.RUNNING ? copy.verbs.running : copy.verbs.done)} ${copy.target}`;
}

describe("toolCopy", () => {
  it("names each hosted tool's verb and target, running and done", () => {
    const cases = [
      [TOOL_NAME.FILE_WRITE, { path: PATH, content: "a\nb\n" }, "Writing deploy.yaml", "Wrote deploy.yaml"],
      [TOOL_NAME.FILE_EDIT, { path: PATH, edits: [{ old_text: "a", new_text: "b" }] }, "Editing deploy.yaml", "Edited deploy.yaml"],
      [TOOL_NAME.HTTP_REQUEST, { url: URL, method: "POST" }, `Requesting POST ${URL}`, `Requested POST ${URL}`],
      [TOOL_NAME.MEMORY_STORE, { key: KEY }, `Remembering ${KEY}`, `Remembered ${KEY}`],
      [TOOL_NAME.MEMORY_FORGET, { key: KEY }, `Forgetting ${KEY}`, `Forgot ${KEY}`],
      [TOOL_NAME.RUN_COMMAND, { command_line: "ls -la" }, "Running ls -la", "Ran ls -la"],
      [TOOL_NAME.SHELL, { command: "make test" }, "Running make test", "Ran make test"],
    ] as const;
    for (const [name, args, running, done] of cases) {
      expect(headerOf(name, args, CELL_STATE.RUNNING)).toBe(running);
      expect(headerOf(name, args, CELL_STATE.SUCCEEDED)).toBe(done);
    }
  });

  it("requests GET when the call names no method, and reads missing targets as empty", () => {
    expect(toolCopy(TOOL_NAME.HTTP_REQUEST, { url: URL }).target).toBe(`GET ${URL}`);
    // No arguments kept at all: nothing is invented, the cell says so.
    expect(toolCopy(TOOL_NAME.MEMORY_STORE, undefined).target).toBe(ARGS_NOT_RECORDED);
    expect(toolCopy(TOOL_NAME.HTTP_REQUEST, undefined)).toMatchObject({ target: ARGS_NOT_RECORDED, verbs: { done: "Requested" } });
    expect(toolCopy(TOOL_NAME.MEMORY_FORGET, {}).target).toBe("");
    expect(toolCopy(TOOL_NAME.FILE_WRITE, { path: 7 }).target).toBe("");
  });

  it("calls an unknown tool by name, its arguments compact and bounded", () => {
    expect(toolCopy("fly_status", { app: "x" }).target).toBe('fly_status({"app":"x"})');
    // An inherited property name is no tool this map knows.
    expect(toolCopy("toString", undefined).target).toBe("toString");
    expect(toolCopy("fly_status", undefined).target).toBe("fly_status");
    expect(toolCopy("fly_status", { note: "y".repeat(500) }).target.endsWith("…)")).toBe(true);
  });

  it("keeps the runner's mark on a cut target, once, and marks no whole one however long", () => {
    expect(toolCopy(TOOL_NAME.HTTP_REQUEST, { url: "https://api.example.com/v1/rep…" }).target).toBe("GET https://api.example.com/v1/rep…");
    expect(toolCopy(TOOL_NAME.FILE_WRITE, { path: "src/deep/fol…" }).target).toBe("src/deep/fol…");
    expect(toolCopy(TOOL_NAME.MEMORY_FORGET, { key: "release-no…" }).target).toBe("release-no…");
    expect(toolCopy(TOOL_NAME.RUN_COMMAND, { command_line: "bun run test --cov…" }).target).toBe("bun run test --cov…");
    expect(toolCopy(TOOL_NAME.SHELL, {command: "a\nb…"}).target).toBe("a…");
    const long = "x".repeat(4_000);
    expect(toolCopy(TOOL_NAME.FILE_WRITE, { path: long }).target).toBe(long);
    expect(toolCopy(TOOL_NAME.RUN_COMMAND, { command_line: long }).target).toBe(long);
  });

  it("names a fetched page by its path, marked only when the cut fell in it", () => {
    const page = (url: string) => toolCopy(TOOL_NAME.WEB_FETCH, { url }).target;
    expect(page("https://example.com/docs/gui…")).toBe("https://example.com/docs/gui…");
    expect(page("https://example.com/docs?token=abc…")).toBe("https://example.com/docs");
    expect(page("https://example.com/docs#sec…")).toBe("https://example.com/docs");
    expect(page("ftp://example.com/docs")).toBe("");
    expect(page("not a url…")).toBe("");
  });

  it("draws an edit or a patch whole for a full read, and nothing it cannot compare", () => {
    expect(fullDiff(TOOL_NAME.FILE_EDIT, { edits: [{ old_text: CLIPPED, new_text: "b" }] })?.[0]).toEqual({ kind: DIFF_ROW.REMOVED, text: CLIPPED });
    // Each replacement's rows, in the order the call listed them.
    expect(fullDiff(TOOL_NAME.FILE_EDIT, { edits: [{ old_text: "a", new_text: "b" }, { old_text: "c", new_text: "d" }] })).toEqual([
      { kind: DIFF_ROW.REMOVED, text: "a" }, { kind: DIFF_ROW.ADDED, text: "b" },
      { kind: DIFF_ROW.REMOVED, text: "c" }, { kind: DIFF_ROW.ADDED, text: "d" },
    ]);
    expect(fullDiff(TOOL_NAME.APPLY_PATCH, { patch: "*** Update File: a.md\n-x\n+y\n+z" })).toEqual([
      { kind: DIFF_ROW.REMOVED, text: "x" }, { kind: DIFF_ROW.ADDED, text: "y" }, { kind: DIFF_ROW.ADDED, text: "z" },
    ]);
    // Not kept, no replacements, a replacement with no old text, or not an edit: no rows.
    expect(fullDiff(TOOL_NAME.FILE_EDIT, undefined)).toBeNull();
    expect(fullDiff(TOOL_NAME.FILE_EDIT, { path: "a.md", old_text: "a", new_text: "b" })).toBeNull();
    expect(fullDiff(TOOL_NAME.FILE_EDIT, { path: "a.md", edits: "a" })).toBeNull();
    expect(fullDiff(TOOL_NAME.FILE_EDIT, { path: "a.md", edits: [] })).toBeNull();
    expect(fullDiff(TOOL_NAME.FILE_EDIT, { path: "a.md", edits: ["a"] })).toBeNull();
    expect(fullDiff(TOOL_NAME.FILE_EDIT, { path: "a.md", edits: [{ old_text: "a", new_text: "b" }, { new_text: "c" }] })).toBeNull();
    expect(fullDiff(TOOL_NAME.FILE_WRITE, { edits: [{ old_text: "a", new_text: "b" }] })).toBeNull();
    // A dropped replacement cannot establish a deletion. An explicitly empty replacement can.
    expect(fullDiff(TOOL_NAME.APPLY_PATCH, {})).toEqual([]);
    expect(fullDiff(TOOL_NAME.FILE_EDIT, { edits: [{ old_text: "gone" }] })).toBeNull();
    expect(fullDiff(TOOL_NAME.FILE_EDIT, { edits: [{ old_text: "gone", new_text: "" }] })).toEqual([{ kind: DIFF_ROW.REMOVED, text: "gone" }]);
  });

  it("draws an edit or a patch in its cell only while no text it comes from may have been cut", () => {
    expect(cellDiff(TOOL_NAME.FILE_EDIT, { edits: [{ old_text: "a", new_text: "b" }] })).toEqual([
      { kind: DIFF_ROW.REMOVED, text: "a" }, { kind: DIFF_ROW.ADDED, text: "b" },
    ]);
    expect(cellDiff(TOOL_NAME.FILE_EDIT, { edits: [{ old_text: "gone", new_text: "" }] })).toEqual([{ kind: DIFF_ROW.REMOVED, text: "gone" }]);
    expect(cellDiff(TOOL_NAME.APPLY_PATCH, { patch: "*** Update File: a.md\n-x\n+y" })).toEqual([
      { kind: DIFF_ROW.REMOVED, text: "x" }, { kind: DIFF_ROW.ADDED, text: "y" },
    ]);
    // A cut old text, new text or patch would draw a change the call never asked for.
    expect(cellDiff(TOOL_NAME.FILE_EDIT, { edits: [{ old_text: CLIPPED, new_text: "b" }] })).toBeNull();
    expect(cellDiff(TOOL_NAME.FILE_EDIT, { edits: [{ old_text: "a", new_text: CLIPPED }] })).toBeNull();
    expect(cellDiff(TOOL_NAME.APPLY_PATCH, { patch: `*** Update File: a.md\n+${CLIPPED}` })).toBeNull();
    // Nothing to draw at all: not kept, not a list of replacements, or not an edit.
    expect(cellDiff(TOOL_NAME.FILE_EDIT, undefined)).toBeNull();
    expect(cellDiff(TOOL_NAME.FILE_EDIT, { edits: "a" })).toBeNull();
    expect(cellDiff(TOOL_NAME.FILE_WRITE, { edits: [{ old_text: "a", new_text: "b" }] })).toBeNull();
  });

  it("replaces the verb with Interrupted, whatever the tool", () => {
    expect(headerOf(TOOL_NAME.FILE_WRITE, { path: PATH }, CELL_STATE.INTERRUPTED)).toBe(`Interrupted ${SHOWN_PATH}`);
  });

  it("names an edit's files and counts as the runner recorded them", () => {
    const changes = [{ path: "src/a.rs", added: 24, removed: 8 }, { path: "README.md", added: 1, removed: 0 }];
    for (const name of [TOOL_NAME.FILE_WRITE, TOOL_NAME.FILE_EDIT, TOOL_NAME.APPLY_PATCH]) {
      expect(toolCopy(name, { path: PATH, content: "a\nb\n" }, changes)).toMatchObject({
        target: "src/a.rs, README.md", body: { kind: TOOL_BODY.CHANGES, changes },
      });
    }
    // The arguments' own path never stands in for a recorded one.
    expect(toolCopy(TOOL_NAME.FILE_EDIT, { path: "other.md", edits: [{ old_text: "a", new_text: "b" }] }, changes).target).toBe("src/a.rs, README.md");
  });

  it("counts nothing from an edit's arguments when the runner recorded no change", () => {
    // Running, failed, or recorded before the runner counted: the path asked for, no counts.
    expect(toolCopy(TOOL_NAME.FILE_WRITE, { path: PATH, content: "a\nb\n" })).toEqual({
      verbs: { running: "Writing", done: "Wrote" }, target: SHOWN_PATH, body: { kind: TOOL_BODY.OUTPUT },
    });
    expect(toolCopy(TOOL_NAME.FILE_EDIT, { path: PATH, edits: [{ old_text: "a", new_text: "b" }] }, []).body).toEqual({ kind: TOOL_BODY.OUTPUT });
    expect(toolCopy(TOOL_NAME.FILE_EDIT, { path: PATH, edits: [{ old_text: CLIPPED, new_text: "b" }] }).body).toEqual({ kind: TOOL_BODY.OUTPUT });
    // A patch's files would be read out of its text: none is named.
    expect(toolCopy(TOOL_NAME.APPLY_PATCH, { patch: "*** Update File: a.md\n-x\n+y" })).toEqual({
      verbs: { running: "Editing", done: "Edited" }, target: "", body: { kind: TOOL_BODY.OUTPUT },
    });
    expect(toolCopy(TOOL_NAME.APPLY_PATCH, undefined).target).toBe(ARGS_NOT_RECORDED);
  });

  it("puts a command's first line on the header, two more on the rail, and counts the rest", () => {
    expect(toolCopy(TOOL_NAME.RUN_COMMAND, { command_line: "a\nb\nc\nd" })).toMatchObject({
      target: `a${CLIP_MARK}`,
      body: { kind: TOOL_BODY.OUTPUT },
    });
    expect(toolCopy(TOOL_NAME.SHELL, {}).target).toBe("");
  });
});

describe("cellState", () => {
  it("reads running, interrupted, the reported outcome, or settled with none", () => {
    expect(cellState(false, undefined, true)).toBe(CELL_STATE.RUNNING);
    // No result on a part that stopped running: its turn ended it.
    expect(cellState(false, undefined, false)).toBe(CELL_STATE.INTERRUPTED);
    expect(cellState(true, TOOL_CALL_STATUS.FAILED, false)).toBe(CELL_STATE.FAILED);
    expect(cellState(true, undefined, false)).toBe(CELL_STATE.SETTLED);
  });
});

describe("outputPreview", () => {
  it("keeps three rows and counts the lines it left out", () => {
    expect(outputPreview(EIGHT_LINES, 8, TOOL_CALL_STATUS.SUCCEEDED)).toEqual({ rows: ["1", "2", "3"], hiddenLines: 5, note: null, cut: false });
    // Without a count, the head's own lines are the whole output.
    expect(outputPreview("a\nb", undefined, TOOL_CALL_STATUS.SUCCEEDED)).toEqual({ rows: ["a", "b"], hiddenLines: 0, note: null, cut: false });
  });

  it("says there was no output, or that none was kept", () => {
    expect(outputPreview(undefined, 0, TOOL_CALL_STATUS.SUCCEEDED).note).toBe(EMPTY_OUTPUT);
    expect(outputPreview(undefined, undefined, undefined).note).toBe(OUTPUT_UNAVAILABLE);
    // Cut off before it reported: nothing says it printed nothing.
    expect(outputPreview(undefined, undefined, TOOL_CALL_STATUS.INTERRUPTED).note).toBe(OUTPUT_UNAVAILABLE);
    expect(outputPreview("", 0, TOOL_CALL_STATUS.FAILED).note).toBe(EMPTY_OUTPUT);
    expect(outputPreview(undefined, 12, TOOL_CALL_STATUS.SUCCEEDED)).toEqual({ rows: [], hiddenLines: 12, note: OUTPUT_UNAVAILABLE, cut: false });
  });

  it("drops a CRLF's carriage return and terminal colour from a row", () => {
    expect(outputPreview("HTTP/1.1 200 OK\r\nok\r\n", 2, TOOL_CALL_STATUS.SUCCEEDED).rows).toEqual(["HTTP/1.1 200 OK", "ok"]);
    expect(outputPreview("\u001B[31merror\u001B[0m", 1, TOOL_CALL_STATUS.FAILED).rows).toEqual(["error"]);
  });

  it("labels one hidden line in the singular", () => {
    expect(moreLinesLabel(1)).toBe("+1 line");
    expect(moreLinesLabel(5)).toBe("+5 lines");
  });
});
