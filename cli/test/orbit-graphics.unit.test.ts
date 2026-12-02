import {expect, test} from "bun:test";
import {orbitGraphicsProbe} from "../src/commands/pet/graphics.ts";
import {ColorMode} from "../src/output/capability.ts";

const QUERY = "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c";
const OK = "\x1b_Gi=31;OK\x1b\\";
const ERROR = "\x1b_Gi=31;EINVAL: unsupported format\x1b\\";
const ATTRIBUTES = "\x1b[?65;1;9c";

test.each([
  {replies: OK + ATTRIBUTES, pixels: true},
  {replies: ATTRIBUTES, pixels: false},
  {replies: ERROR + ATTRIBUTES, pixels: false},
  {replies: ATTRIBUTES + OK, pixels: false},
])("uses the graphics reply before primary device attributes (%p)", async ({replies, pixels}) => {
  const writes: string[] = [];
  const probe = orbitGraphicsProbe({isTTY: true, write: text => writes.push(text)}, {env: {TERM: "xterm-256color"}});
  if (!probe) throw new Error("Expected the terminal to be queried");
  const decision = probe.query();
  expect(writes).toEqual([QUERY]);
  expect(probe.keys(Buffer.from(replies + "q"))).toBe("q");
  expect(await decision).toBe(pixels);
});

test("consumes replies split across bytes and preserves keyboard sequences", async () => {
  const probe = orbitGraphicsProbe({isTTY: true, write: () => true}, {env: {}});
  if (!probe) throw new Error("Expected the terminal to be queried");
  const decision = probe.query();
  let keys = "";
  for (const byte of Buffer.from(`\x1b[D\x1b${OK}${ATTRIBUTES}q`)) keys += probe.keys(Buffer.of(byte));
  expect(keys).toBe("\x1b[D\x1bq");
  expect(await decision).toBe(true);
});

test.each([{TMUX: "1"}, {STY: "1"}, {NO_COLOR: "1"}, {FORCE_COLOR: "0"}])(
  "uses the text court without writing a query with %p", env => {
    const writes: string[] = [];
    expect(orbitGraphicsProbe({isTTY: true, write: text => writes.push(text)}, {env})).toBeUndefined();
    expect(writes).toEqual([]);
  },
);

test("leaves non-terminal and explicitly plain output alone", () => {
  const screen = {write: () => {throw new Error("Query must not be written");}};
  expect(orbitGraphicsProbe({...screen, isTTY: false}, {env: {}})).toBeUndefined();
  expect(orbitGraphicsProbe({...screen, isTTY: true}, {env: {}, mode: ColorMode.NONE})).toBeUndefined();
});

test("uses the text court when the query write is refused", async () => {
  const screen = {isTTY: true, write: () => {throw new Error("Query refused");}};
  const probe = orbitGraphicsProbe(screen, {env: {}});
  if (!probe) throw new Error("Expected the terminal to be queried");
  expect(await probe.query()).toBe(false);
});
