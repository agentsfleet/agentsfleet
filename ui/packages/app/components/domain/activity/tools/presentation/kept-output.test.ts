import { describe, expect, it } from "vitest";
import type { ToolResult } from "../../replies/fleetReplyMessage";
import { keptRows, keptText, linesLeftOut } from "./kept-output";

const SAVED: ToolResult = { outputHead: "line 1\nline 2", outputTail: "line 223\nline 224", outputLineCount: 224 };

describe("keptRows", () => {
  const rows = (outcome: ToolResult | undefined) => keptRows(outcome).map(({ number, text }) => `${number ?? "⋯"}:${text}`);

  it("should number the head from 1 and the tail from where it falls", () => {
    expect(rows(SAVED)).toEqual(["1:line 1", "2:line 2", "⋯:", "223:line 223", "224:line 224"]);
  });

  it("should show a line both ends hold once, and mark no gap when there is none", () => {
    // Four lines, head holds 1-3, tail 3-4: line 3 once, no gap.
    expect(rows({ outputHead: "a\nb\nc", outputTail: "c\nd", outputLineCount: 4 })).toEqual(["1:a", "2:b", "3:c", "4:d"]);
    // Head and tail meet exactly.
    expect(rows({ outputHead: "a", outputTail: "b", outputLineCount: 2 })).toEqual(["1:a", "2:b"]);
  });

  it("should keep the head alone when the tail cannot be placed", () => {
    expect(rows({ outputHead: "a\nb", outputTail: "z" })).toEqual(["1:a", "2:b"]);
    expect(rows({ outputHead: "a\nb", outputTail: "b", outputLineCount: 2 })).toEqual(["1:a", "2:b"]);
    expect(rows({ outputHead: "a", outputLineCount: 9 })).toEqual(["1:a"]);
    expect(rows(undefined)).toEqual([]);
  });
});

describe("keptText", () => {
  it("says how many lines are missing where they are missing", () => {
    expect(linesLeftOut(SAVED)).toBe(220);
    expect(keptText(SAVED)).toBe("line 1\nline 2\n… 220 lines not shown\nline 223\nline 224");
    expect(keptText({ outputHead: "a", outputTail: "c", outputLineCount: 3 })).toBe("a\n… 1 line not shown\nc");
    expect(keptText({ outputHead: "a", outputLineCount: 3 })).toBe("a\n… 2 lines not shown");
  });

  it("marks nothing when the whole output was kept", () => {
    expect(keptText({ outputHead: "a\nb\nc", outputTail: "c\nd", outputLineCount: 4 })).toBe("a\nb\nc\nd");
    expect(keptText({ outputHead: "a" })).toBe("a");
    expect(keptText({})).toBe("");
    expect(linesLeftOut(undefined)).toBe(0);
  });

  it("marks the gap without a number when the trace counted no lines", () => {
    expect(keptText({ outputHead: "a", outputTail: "z" })).toBe("a\n…\nz");
  });
});
