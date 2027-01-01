import { describe, expect, it } from "vitest";

import {
  CLIP_MARK,
  compactArgs,
  firstLine,
  firstString,
  incompleteInput,
  isClipped,
  linesOf,
  outputLines,
  pathArg,
  scalarArg,
  urlArg,
  workspacePath,
} from "./tool-call-text";

describe("tool-call-text", () => {
  it("finds omitted arguments and clipping inside edits without treating long, complete input as partial", () => {
    expect(incompleteInput(undefined)).toBe(true);
    expect(incompleteInput({path: "a.ts", edits: [{old_text: "a", new_text: "updated…"}]})).toBe(true);
    expect(incompleteInput({command_line: "x".repeat(300), options: [null, 5, false]})).toBe(false);
  });

  it("reads a cut from the runner's mark, never from a length", () => {
    expect(isClipped("src/deep/fol…")).toBe(true);
    for (const whole of ["", "short", "x".repeat(256), "€".repeat(85), "x".repeat(4_000)]) expect(isClipped(whole)).toBe(false);
  });

  it("names a URL argument's page, keeping the mark only for a cut path", () => {
    expect(urlArg("https://example.com/a/b…")?.page).toBe("https://example.com/a/b…");
    expect(urlArg("https://example.com/a?q=1…")?.page).toBe("https://example.com/a");
    expect(urlArg("https://example.com/a#b…")?.page).toBe("https://example.com/a");
    expect(urlArg("https://example.com/a?q=1")?.page).toBe("https://example.com/a");
    expect(urlArg("nowhere…")).toBeNull();
  });

  it("shows a sandbox path relative to the workspace, with the runner's mark if cut", () => {
    expect(workspacePath("/workspace/deploy.yaml")).toBe("deploy.yaml");
    expect(workspacePath("/etc/hosts")).toBe("/etc/hosts");
    expect(pathArg({ path: "/workspace/a.md" })).toBe("a.md");
    expect(pathArg({ path: 7 })).toBe("");
    expect(pathArg({ path: "/workspace/docs/gui…" })).toBe("docs/gui…");
  });

  it("splits lines, a final break ending the last", () => {
    expect(linesOf("a\nb\n")).toEqual(["a", "b"]);
    expect(linesOf("a\r\nb")).toEqual(["a", "b"]);
    expect(linesOf("")).toEqual([]);
  });

  it("test_output_drops_terminal_control", () => {
    const coloured = "\u001B[32mok\u001B[0m 3 passed\n\u001B]0;title\u0007build\u001B=\n";
    expect(outputLines(coloured)).toEqual(["ok 3 passed", "build"]);
    expect(outputLines("10%\r50%\r100% done\nnext")).toEqual(["100% done", "next"]);
    // CRLF still ends a line rather than overwriting it.
    expect(outputLines("a\r\nb\r\n")).toEqual(["a", "b"]);
    // A return that ends the line overwrites nothing: its text stays on screen.
    expect(outputLines("progress 50%\r")).toEqual(["progress 50%"]);
    expect(outputLines("a\r\r\n")).toEqual(["a"]);
  });

  it("should drop every kind of escape a terminal swallows, and keep the text around it", () => {
    const E = "\u001B";
    const cases: ReadonlyArray<readonly [string, string[]]> = [
      [`${E}(Bok`, ["ok"]], // charset, from `tput sgr0`
      [`${E}7saved${E}8`, ["saved"]], // cursor save and restore
      [`${E}]0;title${E}\\after`, ["after"]], // OSC ended by ST
      [`${E}]0;cut title\nnext`, ["", "next"]], // OSC the output cut before its end
      [`${E}_Gf=100;AAAA${E}\\img`, ["img"]], // APC (kitty graphics)
      [`${E}Pq#0;2${E}\\x`, ["x"]], // DCS (sixel)
      [`${E}>keys`, ["keys"]], // keypad mode
      ["plain [x] (y) text", ["plain [x] (y) text"]],
    ];
    for (const [input, lines] of cases) expect([JSON.stringify(input), outputLines(input)]).toEqual([JSON.stringify(input), lines]);
  });

  it("takes the first spelling present, and ids as strings or numbers", () => {
    expect(firstString({ content: "hi", text: "first" }, ["text", "content"])).toBe("first");
    expect(firstString({ content: "hi" }, ["text", "content"])).toBe("hi");
    expect(firstString({ text: 3 }, ["text"])).toBeUndefined();
    expect(scalarArg({ process_id: 7 }, "process_id")).toBe("7");
    expect(scalarArg({ process_id: "s1" }, "process_id")).toBe("s1");
    expect(scalarArg({ process_id: true }, "process_id")).toBeUndefined();
  });

  it("names a text by its first line, marked when more follows or it was cut", () => {
    expect(firstLine("one line")).toBe("one line");
    expect(firstLine("first\nsecond")).toBe(`first${CLIP_MARK}`);
    expect(firstLine("trailing\n")).toBe("trailing");
    expect(firstLine("cut by the run…")).toBe("cut by the run…");
    expect(firstLine("x".repeat(4_000))).toBe("x".repeat(4_000));
    expect(firstLine("")).toBe("");
  });

  it("shows arguments compact and bounded", () => {
    expect(compactArgs({ app: "x" })).toBe('({"app":"x"})');
    expect(compactArgs({ note: "y".repeat(500) }).endsWith("…)")).toBe(true);
  });
});
