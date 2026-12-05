import {afterEach, beforeEach, expect, spyOn, test} from "bun:test";
import {mkdtempSync, rmSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {PassThrough} from "node:stream";
import {inflateSync} from "node:zlib";
import {stripVTControlCharacters} from "node:util";
import {runCli} from "../src/cli.ts";
import {playOrbit} from "../src/commands/pet/play.ts";
import {ORBIT_LAUNCH_MS, ORBIT_OPENING_SPEED} from "../src/commands/pet/orbit-launch.ts";
import {REDUCED_MOTION_ENV} from "../src/constants/env.ts";
import {SIGINT, SIGTERM} from "../src/constants/signals.ts";
import {ORBIT_PIXEL_HEIGHT, ORBIT_PIXEL_WIDTH} from "../src/commands/pet/orbit-pixels.ts";
import {terminal} from "../src/output/palette.ts";

let state: string;
beforeEach(() => {state = mkdtempSync(join(tmpdir(), "agentsfleet-pet-"));});
afterEach(() => rmSync(state, {recursive: true, force: true}));

const DEVICE_QUERY = "\x1b[c";
const DEVICE_ATTRIBUTES = "\x1b[?65;1;9c";
const GRAPHICS_OK = "\x1b_Gi=31;OK\x1b\\";

function harness(args: readonly string[], {
  tty = false, interactive = false, term = "xterm-256color", columns = 80, noColor = "",
  reply = DEVICE_ATTRIBUTES, resizeOnQuery = false, reducedMotion = "",
} = {}) {
  let stdout = "";
  let stderr = "";
  let requests = 0;
  const raw: boolean[] = [];
  const fetchImpl = async () => {requests += 1; throw new Error("Orbit must stay local");};
  fetchImpl.preconnect = () => undefined;
  const input = Object.assign(new PassThrough(), {isTTY: interactive, isRaw: false, setRawMode: (mode: boolean) => raw.push(mode)});
  const screen = {isTTY: tty, columns, rows: 24, write: (text: string) => {
    stdout += text;
    if (text.endsWith(DEVICE_QUERY)) {
      if (resizeOnQuery) screen.columns -= 2;
      input.write(reply);
    }
    return true;
  }};
  const code = runCli(args, {
    env: {AGENTSFLEET_STATE_DIR: state, TERM: term, NO_COLOR: noColor, [REDUCED_MOTION_ENV]: reducedMotion},
    stdin: input,
    stdout: screen,
    stderr: {isTTY: tty, columns: 80, rows: 24, write: text => {stderr += text; return true;}},
    fetchImpl,
  });
  const result = async () => ({code: await code, stdout, stderr, requests});
  return {input, screen, raw, result, read: () => stdout};
}

async function appeared(read: () => string, text: string) {
  for (let attempt = 0; attempt < 360 && !read().includes(text); attempt += 1) await Bun.sleep(5);
  expect(read()).toContain(text);
}

test.each([{args: ["pet"]}, {args: ["pet", "--json"]}, {args: ["--json", "pet"]}])("pet keeps the same local machine output for %j", async ({args}) => {
  const result = await harness(args).result();
  expect(result).toEqual({code: 0, stdout: '{\n  "name": "Orbit"\n}\n', stderr: "", requests: 0});
});

test("pet help names the paddle game without making a request", async () => {
  const result = await harness(["pet", "--help"]).result();
  expect(result.code).toBe(0);
  expect(result.stdout).toContain("terminal paddle game");
  expect(result.stdout).toContain("--json");
  expect(result.requests).toBe(0);
});

test("plays, scores, restarts and restores the terminal on Q", async () => {
  const game = harness(["pet"], {tty: true, interactive: true, columns: 60});
  const finished = game.result();
  try {
    await appeared(game.read, "Space serve");
    game.input.write("\u001b[D");
    game.input.write("\u001b[C");
    game.input.write("A");
    game.input.write("D");
    game.input.write("z");
    game.input.write(" ");
    const plain = () => stripVTControlCharacters(game.read());
    await appeared(plain, "Score 00050 Best 00050");
    await appeared(plain, "Missed! Space serve");
    const frames = plain().split("Orbit  Score");
    expect(frames.at(-2)).toContain("|::                           o   ::|");
    expect(frames.at(-1)).toContain("|::        *      o               ::|");
    expect(frames.at(-1)).toContain("Lives [oo.]");
    game.input.write("R");
    expect(plain().split("Score 00050").at(-1)).toContain("Score 00000 Best 00050");
  } finally {
    game.input.write("Q");
    await finished;
  }
  const result = await finished;
  expect(result).toMatchObject({code: 0, requests: 0, stderr: ""});
  expect(result.stdout).toEndWith(terminal.closeScreen);
  expect(result.stdout).toContain("\u001b[38;5;");
  expect(game.raw).toEqual([true, false]);
  expect(game.input.listenerCount("data")).toBe(0);
});

test("opens a larger centered court on a cleared screen", async () => {
  const game = harness(["pet"], {tty: true, interactive: true, noColor: "1"});
  try {
    await appeared(game.read, "Space serve");
    const frame = game.read();
    expect(frame).toStartWith(terminal.openScreen + terminal.cursorAt(2, 7));
    const rows = [...frame.matchAll(/\x1b\[(\d+);(\d+)H\x1b\[K([^\x1b]+)/gu)];
    expect(rows).toHaveLength(21);
    expect(rows.every((row, index) => Number(row[1]) === index + 2 && row[2] === "7")).toBe(true);
    const board = rows.slice(1, -2).map(row => row[3]);
    expect(board).toHaveLength(18);
    expect(board.every(line => line?.length === 68)).toBe(true);
  } finally {
    game.input.write("q");
    expect((await game.result()).stdout).toEndWith(terminal.closeScreen);
  }
});

test("keeps the game readable in a terminal with color disabled", async () => {
  const game = harness(["pet"], {tty: true, interactive: true, noColor: "1"});
  await appeared(game.read, "Orbit  Score 00000 Best 00000");
  game.input.write("q");
  const result = await game.result();
  expect(result.stdout).toContain("Lives [ooo]");
  expect(result.stdout).not.toContain("\u001b[38;5;");
  expect(result.stdout).not.toContain("\x1b_G");
});

test("draws and removes a pixel court after a graphics acknowledgement", async () => {
  const game = harness(["pet"], {tty: true, interactive: true, reply: GRAPHICS_OK + DEVICE_ATTRIBUTES});
  try {
    await appeared(game.read, "\x1b_Ga=T");
    const match = /\x1b_Ga=T,i=(\d+),f=32,[^;]+;([^\x1b]+)\x1b\\((?:\x1b_Gm=[01];[^\x1b]+\x1b\\)*)/u.exec(game.read());
    const id = match?.[1];
    const pixels = match?.[2];
    if (!id || !pixels) throw new Error("Pixel frame was not transmitted");
    const continuation = (match?.[3] ?? "").replaceAll(/\x1b_Gm=[01];([^\x1b]+)\x1b\\/gu, "$1");
    const rgba = inflateSync(Buffer.from(pixels + continuation, "base64"));
    const width = ORBIT_PIXEL_WIDTH * 4;
    const height = ORBIT_PIXEL_HEIGHT * 4;
    expect(rgba).toHaveLength(width * height * 4);
    const alphaAt = (x: number, y: number) => rgba[(y * width + x) * 4 + 3];
    expect(alphaAt(0, height / 2)).toBe(0);
    expect(alphaAt(width / 2, height - 1)).toBe(0);
    expect(alphaAt(width / 2, height - 6)).toBeGreaterThan(0);
    expect(alphaAt(width / 2, height - 6)).toBeLessThan(255);
    expect(alphaAt(width / 2, height / 2)).toBe(255);
    expect(game.read()).toContain(terminal.cursorAt(3, 1) + "\x1b_Ga=T");
    expect(game.read()).toContain(",c=79,r=20,");
    game.input.write(" ");
    await appeared(game.read, "Rally x1");
    expect(game.read().split(`a=T,i=${id},`).length).toBeGreaterThanOrEqual(3);
    game.input.write("q");
    expect((await game.result()).stdout).toContain(`a=d,d=I,i=${id},q=2`);
  } finally {
    game.input.write("q");
    await game.result();
  }
});

test("clears the opening sparks on serve and redraws them on restart", async () => {
  const game = harness(["pet"], {tty: true, interactive: true, noColor: "1"});
  const lastFrame = () => game.read().split("Orbit  Score").at(-1) ?? "";
  const sparks = /\|(?:\[\]|::) +[+.]/u;
  try {
    await appeared(lastFrame, "Space serve");
    expect(lastFrame()).toMatch(sparks);
    game.input.write(" ");
    expect(lastFrame()).toContain("Rally x1");
    expect(lastFrame()).not.toMatch(sparks);
    game.input.write("r");
    expect(lastFrame()).toMatch(sparks);
    await Bun.sleep(ORBIT_LAUNCH_MS[ORBIT_OPENING_SPEED] + 80);
    expect(lastFrame()).toContain("Space serve");
    expect(lastFrame()).not.toMatch(sparks);
  } finally {
    game.input.write("q");
    await game.result();
  }
});

test("honors reduced motion at launch and restart", async () => {
  const game = harness(["pet"], {tty: true, interactive: true, noColor: "1", reducedMotion: "1"});
  try {
    await appeared(game.read, "Space serve");
    const first = game.read().slice(terminal.openScreen.length);
    await Bun.sleep(90);
    expect(game.read()).toBe(terminal.openScreen + first);
    game.input.write("r");
    await Bun.sleep(90);
    expect(game.read()).toBe(terminal.openScreen + first + first);
  } finally {
    game.input.write("q");
    await game.result();
  }
});

test("quits while the device attributes reply is pending", async () => {
  const game = harness(["pet"], {tty: true, interactive: true, reply: "q"});
  expect(await game.result()).toMatchObject({code: 0, requests: 0, stderr: ""});
  expect(game.read()).not.toContain(terminal.openScreen);
  expect(game.raw).toEqual([true, false]);
});

test.each([
  {kind: "missing", reply: ""},
  {kind: "partial", reply: "\x1b_Gi=31;"},
])("uses the text court and accepts keys after a $kind probe reply", async ({reply}) => {
  const game = harness(["pet"], {tty: true, interactive: true, reply});
  try {
    await appeared(game.read, "Space serve");
    expect(game.read()).toContain(terminal.openScreen + terminal.cursorAt(2, 7));
    expect(game.read()).not.toContain("\x1b_Ga=T");
  } finally {
    game.input.write("q");
    expect((await game.result()).stdout).toEndWith(terminal.closeScreen);
  }
});

test("a resize during the graphics probe leaves the original screen in place", async () => {
  const game = harness(["pet"], {tty: true, interactive: true, resizeOnQuery: true});
  const result = await game.result();
  expect(result.stdout).toContain("Terminal resized.");
  expect(result.stdout).not.toContain(terminal.openScreen);
});

test("plays the text court when raw mode is refused", async () => {
  const input = Object.assign(new PassThrough(), {isTTY: true, setRawMode: () => {throw new Error("Raw mode refused");}});
  let text = "";
  const screen = {isTTY: true, columns: 80, rows: 24, write: (chunk: string) => {text += chunk;}};
  const result = playOrbit(input, screen, new AbortController().signal, {env: {TERM: "xterm-256color"}});
  await appeared(() => text, "Space serve");
  input.write("q\n");
  expect(await result).toBe("quit");
  expect(text).not.toContain(DEVICE_QUERY);
});

test("starts muted and plays a star effect after sound is enabled", async () => {
  const lookup = spyOn(Bun, "which").mockReturnValue(null);
  const game = harness(["pet"], {tty: true, interactive: true});
  try {
    await appeared(game.read, "S sound off");
    expect(game.read()).not.toContain(terminal.bell);
    game.input.write("s ");
    await appeared(() => stripVTControlCharacters(game.read()), "Score 00050 Best 00050");
    expect(game.read().split(terminal.bell)).toHaveLength(3);
    expect(game.read()).toContain("S sound on");
    game.input.write("s");
    expect(game.read().split("S sound on").at(-1)).toContain("S sound off");
  } finally {
    game.input.write("q");
    await game.result();
    lookup.mockRestore();
  }
});

test.each([SIGINT, SIGTERM, "keyboard"] as const)("restores the terminal after %s", async signal => {
  const beforeInterrupt = process.listenerCount(SIGINT);
  const beforeTerminate = process.listenerCount(SIGTERM);
  const game = harness(["pet"], {tty: true, interactive: true});
  await appeared(game.read, "Space serve");
  if (signal === "keyboard") game.input.write("\u0003");
  else process.emit(signal);
  const result = await game.result();
  expect(result.code).toBe(130);
  expect(result.requests).toBe(0);
  expect(result.stdout).toEndWith(terminal.closeScreen);
  expect(result.stderr).toContain("Orbit interrupted");
  expect(process.listenerCount(SIGINT)).toBe(beforeInterrupt);
  expect(process.listenerCount(SIGTERM)).toBe(beforeTerminate);
});

test.each([
  [{tty: true}, "interactive terminal"],
  [{tty: true, interactive: true, term: "dumb"}, "interactive terminal"],
  [{tty: true, interactive: true, columns: 20}, "Make your terminal larger"],
] as const)("prints a useful message when Orbit cannot draw with %j", async (options, message) => {
  const game = harness(["pet"], options);
  expect(await game.result()).toMatchObject({code: 0, stdout: expect.stringContaining(message), requests: 0});
  expect(game.raw).toEqual([]);
});

test("finishes on input EOF and stops using cursor coordinates after resize", async () => {
  const ended = harness(["pet"], {tty: true, interactive: true});
  await appeared(ended.read, "Space serve");
  ended.input.end();
  expect(await ended.result()).toMatchObject({code: 0, requests: 0});
  const resized = harness(["pet"], {tty: true, interactive: true});
  await appeared(resized.read, "Space serve");
  resized.screen.columns = 26;
  expect(await resized.result()).toMatchObject({code: 0, stdout: expect.stringContaining("Terminal resized.")});
  expect(resized.read().split(terminal.closeScreen)[1]).toBe("Terminal resized. Run `agentsfleet pet` to play again.\n");
  expect(resized.raw).toEqual([true, false]);
});

test("resumes paused input and restores it after the game", async () => {
  const game = harness(["pet"], {tty: true, interactive: true});
  game.input.pause();
  await appeared(game.read, "Space serve");
  game.input.write("q");
  expect(await game.result()).toMatchObject({code: 0, requests: 0});
  expect(game.input.isPaused()).toBe(true);
  expect(game.raw).toEqual([true, false]);
});

test("clears the game if input closes without EOF", async () => {
  const game = harness(["pet"], {tty: true, interactive: true});
  await appeared(game.read, "Space serve");
  game.input.destroy();
  const result = await game.result();
  expect(result).toMatchObject({code: 0, requests: 0});
  expect(result.stdout).toEndWith(terminal.closeScreen);
  expect(game.raw).toEqual([true, false]);
});

test.each(["opening", "redraw"] as const)("restores the terminal after a failed %s write", async failure => {
  const game = harness(["pet"], {tty: true, interactive: true});
  const write = game.screen.write;
  game.screen.write = text => {
    const opening = text.startsWith(terminal.openScreen);
    if (stripVTControlCharacters(text).includes("Score 00000") && opening === (failure === "opening")) {
      throw new Error("Screen unavailable");
    }
    return write(text);
  };
  try {
    if (failure === "redraw") {
      await appeared(game.read, "Space serve");
      game.input.write("a");
    }
    const result = await game.result();
    expect(result.stderr).toContain("Could not draw Orbit");
    expect(game.raw).toEqual([true, false]);
    expect(result.stdout).toEndWith(terminal.closeScreen);
  } finally {
    game.input.write("q");
    await game.result();
  }
});

test("an already canceled game leaves the terminal alone", async () => {
  const input = Object.assign(new PassThrough(), {isTTY: true, setRawMode: () => {throw new Error("raw mode touched");}});
  const screen = {columns: 80, rows: 24, write: () => {throw new Error("screen touched");}};
  expect(await playOrbit(input, screen, AbortSignal.abort())).toBe("interrupted");
});
