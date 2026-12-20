// Unit tests for src/output/capability.js — color-mode detection.
//
// Decision order (per docs/DESIGN_SYSTEM.md and the spec): NO_COLOR →
// !isTTY → FORCE_COLOR → TERM/COLORTERM. JSON-mode short-circuit lives
// in the command branching, not in the detector.

import { describe, test, expect, beforeEach } from "bun:test";
import {
  ColorMode,
  detectColorMode,
  isTty,
  noteBasic16IfFirst,
  resetCapabilityWarning,
} from "../src/output/capability.ts";
import { makeBufferStream } from "./helpers.ts";

function makeTtyStream() {
  const b = makeBufferStream();
  b.stream.isTTY = true;
  return b;
}

function makeNonTtyStream() {
  return makeBufferStream();
}

beforeEach(() => {
  resetCapabilityWarning();
});

describe("detectColorMode", () => {
  test.each([
    { label: "NO_COLOR=1 returns 'none' even in a 256-color TTY", env: { NO_COLOR: "1", TERM: "xterm-256color", COLORTERM: "truecolor" }, tty: true, expected: ColorMode.NONE },
    { label: "NO_COLOR=true (non-empty) returns 'none'", env: { NO_COLOR: "true" }, tty: true, expected: ColorMode.NONE },
    { label: "NO_COLOR='' (empty string) is treated as unset — does not disable", env: { NO_COLOR: "", TERM: "xterm-256color" }, tty: true, expected: ColorMode.XTERM256 },
    { label: "non-TTY pipe with TERM=xterm-256color returns 'none'", env: { TERM: "xterm-256color" }, tty: false, expected: ColorMode.NONE },
    { label: "non-TTY pipe with COLORTERM=truecolor returns 'none'", env: { COLORTERM: "truecolor" }, tty: false, expected: ColorMode.NONE },
    { label: "FORCE_COLOR=2 + non-TTY returns 'xterm256'", env: { FORCE_COLOR: "2" }, tty: false, expected: ColorMode.XTERM256 },
    { label: "FORCE_COLOR=1 + non-TTY returns 'basic16'", env: { FORCE_COLOR: "1" }, tty: false, expected: ColorMode.BASIC16 },
    { label: "FORCE_COLOR=0 forces 'none' even in a TTY", env: { FORCE_COLOR: "0", TERM: "xterm-256color" }, tty: true, expected: ColorMode.NONE },
    { label: "FORCE_COLOR=3 returns 'xterm256' (no distinct truecolor tier)", env: { FORCE_COLOR: "3" }, tty: false, expected: ColorMode.XTERM256 },
    { label: "TERM=xterm-256color in TTY returns 'xterm256'", env: { TERM: "xterm-256color" }, tty: true, expected: ColorMode.XTERM256 },
    { label: "TERM=screen-256color returns 'xterm256'", env: { TERM: "screen-256color" }, tty: true, expected: ColorMode.XTERM256 },
    { label: "TERM=xterm (no 256color) returns 'basic16'", env: { TERM: "xterm" }, tty: true, expected: ColorMode.BASIC16 },
    { label: "TERM=screen (no 256color) returns 'basic16'", env: { TERM: "screen" }, tty: true, expected: ColorMode.BASIC16 },
    { label: "TERM=vt100 returns 'basic16'", env: { TERM: "vt100" }, tty: true, expected: ColorMode.BASIC16 },
    { label: "TERM=dumb returns 'none'", env: { TERM: "dumb" }, tty: true, expected: ColorMode.NONE },
    { label: "TERM='' (empty) returns 'none'", env: { TERM: "" }, tty: true, expected: ColorMode.NONE },
    { label: "COLORTERM=truecolor wins over TERM=xterm", env: { TERM: "xterm", COLORTERM: "truecolor" }, tty: true, expected: ColorMode.XTERM256 },
    { label: "COLORTERM=24bit returns 'xterm256'", env: { COLORTERM: "24bit" }, tty: true, expected: ColorMode.XTERM256 },
  ])("$label", ({ env, tty, expected }) => {
    const stream = (tty ? makeTtyStream() : makeNonTtyStream()).stream;
    expect(detectColorMode(env, stream)).toBe(expected);
  });
});

describe("isTty", () => {
  test("returns true when stream.isTTY is true", () => {
    const tty = makeTtyStream();
    expect(isTty(tty.stream)).toBe(true);
  });

  test("returns false when stream.isTTY is undefined", () => {
    const pipe = makeNonTtyStream();
    expect(isTty(pipe.stream)).toBe(false);
  });

  test("returns false when stream is null", () => {
    // `isTty(stream: IsTtyStream = process.stdout)` defaults to process.stdout
    // but defensively coerces missing/null. Test that path; cast at boundary
    // because the public type does not include `null`.
    expect(isTty(null as unknown as undefined)).toBe(false);
  });
});

describe("noteBasic16IfFirst — fires once per process", () => {
  test("first call writes one notice line; second call is silent", () => {
    const stderr = makeTtyStream();
    noteBasic16IfFirst(stderr.stream);
    const first = stderr.read();
    expect(first).toContain("note: terminal advertises <256 colors");

    noteBasic16IfFirst(stderr.stream);
    const second = stderr.read();
    expect(second).toBe(first);
  });

  test("does not write to a non-TTY stderr", () => {
    const stderr = makeNonTtyStream();
    noteBasic16IfFirst(stderr.stream);
    expect(stderr.read()).toBe("");
  });
});
