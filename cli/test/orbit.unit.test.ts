import {expect, test} from "bun:test";
import {stripVTControlCharacters} from "node:util";
import {ColorMode} from "../src/output/capability.ts";
import {moveOrbit, orbitFrame, orbitLayout, orbitTickMs, ORBIT_COLUMNS, ORBIT_ROWS, serveOrbit, startOrbit, stepOrbit} from "../src/commands/pet/orbit.ts";
import {terminal} from "../src/output/palette.ts";
import {ORBIT_PIXEL_WIDTH, renderOrbitPixels} from "../src/commands/pet/orbit-pixels.ts";
import {ORBIT_LAUNCH_MS, orbitLaunchFrame} from "../src/commands/pet/orbit-launch.ts";

function pixel(state: ReturnType<typeof startOrbit>, x: number, y: number, launch?: number): number[] {
  const offset = (y * ORBIT_PIXEL_WIDTH + x) * 3;
  const frame = launch === undefined ? undefined : orbitLaunchFrame(launch, "fast");
  return [...renderOrbitPixels(state, frame).subarray(offset, offset + 3)];
}

const ESC = "\u001b[";

test("staggers wall hits and lets the brick chips fall and fade", () => {
  const ignition = orbitLaunchFrame(0, "fast");
  expect(ignition.hits).toEqual([]);
  expect(ignition.sparks[0]).toMatchObject({x: 0.18, y: 0.89});
  const firstHit = orbitLaunchFrame(460, "fast");
  expect(firstHit.hits.map(({x, y}) => [x, y])).toEqual([[0, 0.32]]);
  const falling = orbitLaunchFrame(965, "fast");
  expect(falling.hits.map(({x, y}) => [x, y])).toEqual([[0, 0.32], [0.60, 0], [1, 0.55], [0.34, 1]]);
  expect(falling.chips[0]?.y).toBeGreaterThan(firstHit.chips[0]?.y ?? 1);
  expect(falling.chips[0]?.brightness).toBeLessThan(firstHit.chips[0]?.brightness ?? 0);
  expect(orbitLaunchFrame(ORBIT_LAUNCH_MS.fast, "fast")).toEqual({sparks: [], chips: [], hits: []});

  const game = startOrbit();
  expect(pixel(game, 18, 36, 460)).toEqual([196, 107, 62]);
  expect(pixel(game, 19, 40, 460)).toEqual([66, 84, 106]);
  expect(pixel(game, 19, 40, ORBIT_LAUNCH_MS.fast)).toEqual(pixel(game, 19, 40));
});

test("uses the same paths at the slow and fast launch speeds", () => {
  expect(orbitLaunchFrame(500, "fast").hits).toHaveLength(1);
  expect(orbitLaunchFrame(500, "slow").hits).toHaveLength(0);
  expect(orbitLaunchFrame(800, "slow")).toEqual(orbitLaunchFrame(500, "fast"));
  expect(orbitLaunchFrame(ORBIT_LAUNCH_MS.slow, "slow")).toEqual({sparks: [], chips: [], hits: []});
});

test("draws the three-pixel rose paddle just above the floor", () => {
  const game = startOrbit();
  expect(pixel(game, 111, 96)).toEqual([12, 17, 30]);
  expect(pixel(game, 111, 97)).toEqual([255, 220, 231]);
  expect(pixel(game, 111, 98)).toEqual([213, 71, 125]);
  expect(pixel(game, 111, 99)).toEqual([120, 43, 82]);
  expect(pixel(game, 111, 100)).toEqual([12, 17, 30]);
});

test("draws a fixed-size colorful court with a readable plain-text fallback", () => {
  const frame = orbitFrame(startOrbit());
  expect(frame).toHaveLength(ORBIT_ROWS);
  expect(frame[0]).toBe("Orbit  Score 00000 Best 00000");
  expect(frame[1]).toContain("Lives [ooo]");
  expect(frame[2]).toBe("|[]" + " ".repeat(31) + "[]|");
  expect(frame[3]).toContain("*");
  expect(frame[7]).toContain("o");
  expect(frame[8]).toContain("[===]");
  expect(frame[9]).toBe("|::" + " ".repeat(31) + "::|");
  expect(frame[10]).toContain("====:====:");
  expect(frame.slice(1, 11).every(row => row.length === ORBIT_COLUMNS)).toBe(true);
  expect(frame.at(-1)).toBe("Space serve  S sound off");
  expect(frame.every(row => row.length <= ORBIT_COLUMNS && /^[ -~]+$/u.test(row))).toBe(true);
  const colored = orbitFrame(startOrbit(), {mode: ColorMode.XTERM256});
  expect(colored[3]).toContain(`${ESC}38;5;220m*`);
  expect(colored[8]).toContain(`${ESC}38;5;183m[`);
  expect(colored.map(stripVTControlCharacters)).toEqual([...frame]);
  expect(orbitFrame(startOrbit(100_000))[0]).toContain("Best 100K");
});

test("aims with the paddle, multiplies the score on a streak and speeds up on the fourth return", () => {
  const playing = serveOrbit(startOrbit());
  const right = stepOrbit({...playing, ballX: 16, vertical: 1});
  expect(right).toMatchObject({ballX: 17, ballY: 6, horizontal: 1, vertical: -1, streak: 1, score: 10});
  const left = stepOrbit({...right, ballX: 13, ballY: 5, vertical: 1, returns: 3});
  expect(left).toMatchObject({ballX: 14, horizontal: -0.5, vertical: -1, streak: 2, score: 30, returns: 4});
  expect(orbitTickMs(left)).toBeLessThan(orbitTickMs(playing));
  expect(orbitFrame(left)[1]).toBe(orbitFrame(playing)[1]);
  expect(orbitFrame(left).at(-1)).toBe("Rally x2 +20  S sound off");
  expect(stepOrbit({...playing, ballX: 30, ballY: 1})).toMatchObject({ballX: 29, ballY: 0, horizontal: -1, vertical: 1});
  expect(stepOrbit({...playing, ballX: 0, horizontal: -1})).toMatchObject({ballX: 1, horizontal: 1});
});

test("a center hit rebounds from the paddle row and a slow shot reflects from the wall", () => {
  const playing = serveOrbit(startOrbit());
  const contact = stepOrbit({...playing, ballX: 14, vertical: 1});
  expect(contact).toMatchObject({ballX: 15, ballY: 6, horizontal: 0, returns: 1});
  expect(stepOrbit(contact)).toMatchObject({ballX: 15, ballY: 5, returns: 1});
  const wall = stepOrbit({...playing, ballX: 0, horizontal: -0.5});
  expect(wall).toMatchObject({ballX: 0.5, horizontal: 0.5});
});

test("flashes at the brick and paddle before showing the rebound", () => {
  const playing = serveOrbit(startOrbit());
  const ceiling = stepOrbit({...playing, ballX: 14, ballY: 1});
  expect(ceiling.impact).toEqual({kind: "ceiling", x: 15});
  expect(pixel(ceiling, 111, 4)).toEqual([249, 193, 75]);
  expect(stepOrbit(ceiling).impact).toBeUndefined();

  const paddle = stepOrbit({...playing, ballX: 15, horizontal: 0, vertical: 1});
  expect(paddle.impact).toEqual({kind: "paddle", x: 15});
  expect(pixel(paddle, 107, 96)).toEqual([249, 193, 75]);
  expect(pixel(paddle, 111, 94)).toEqual([101, 245, 220]);
  expect(stepOrbit(paddle).impact).toBeUndefined();
});

test("a ball that arrives at a visible edge from the side still rebounds", () => {
  const playing = serveOrbit(startOrbit());
  const grazed = stepOrbit({...playing, ballX: 12, horizontal: 0.5, vertical: 1});
  expect(grazed).toMatchObject({ballX: 12.5, returns: 1, lives: 3, horizontal: -1});
  expect(orbitFrame(grazed)[7]?.[16]).toBe("o");
  const missed = stepOrbit({...playing, ballX: 11.5, horizontal: 0.5, vertical: 1});
  expect(missed).toMatchObject({ballY: 6, phase: "playing", lives: 3, returns: 0});
});

test.each([
  {edge: "left", ballX: 13, horizontal: -1, projectedX: 12},
  {edge: "right", ballX: 17, horizontal: 1, projectedX: 18},
] as const)("returns a ball that grazes the $edge paddle edge between frames", ({ballX, horizontal, projectedX}) => {
  const playing = serveOrbit(startOrbit());
  expect(stepOrbit({...playing, ballX, horizontal, vertical: 1})).toMatchObject({
    ballX: projectedX, ballY: 6, horizontal, vertical: -1, score: 10, returns: 1, lives: 3,
  });
});

test("collects the opening star for points and preserves the session best on restart", () => {
  let state = serveOrbit(startOrbit());
  for (let tick = 0; tick < 4; tick += 1) state = stepOrbit(state);
  expect(state).toMatchObject({ballX: 19, ballY: 1, target: 1, score: 50, best: 50});
  expect(startOrbit(state.best)).toMatchObject({best: 50, score: 0, streak: 0, phase: "ready", target: 0});
});

test("keeps a star visually distinct from the ball on an adjacent tile", () => {
  const approach = {...serveOrbit(startOrbit()), target: 2, ballX: 25, ballY: 3};
  const near = stepOrbit(approach);
  expect(near.score).toBe(0);
  expect(orbitFrame(near)[4]).toMatch(/o.*\*/u);
  expect(stepOrbit({...approach, ballX: 26}).score).toBe(50);
});

test("the pickup burst stays at the collected star and reduced motion keeps its score", () => {
  let state = serveOrbit(startOrbit());
  for (let tick = 0; tick < 4; tick++) state = stepOrbit(state);
  expect(orbitFrame(state).at(-1)).toContain("Star collected +50");
  const animated = renderOrbitPixels(state);
  const still = renderOrbitPixels(state, undefined, false);
  const at = (21 + 19 * 6 + 4 + 24 * ORBIT_PIXEL_WIDTH) * 3;
  expect([...animated.subarray(at, at + 3)]).toEqual([225, 255, 246]);
  expect(still.subarray(at, at + 3)).not.toEqual(animated.subarray(at, at + 3));
  const quiet = orbitFrame(state, undefined, false, 1, undefined, false);
  expect(quiet[3]).not.toContain("+");
  expect(quiet.at(-1)).toContain("Star collected +50");
});

test("keeps the paddle on court and follows it before the first serve", () => {
  expect(moveOrbit({...startOrbit(), paddle: 0}, -1).paddle).toBe(0);
  expect(moveOrbit({...startOrbit(), paddle: 26}, 1).paddle).toBe(26);
  expect(serveOrbit(moveOrbit(startOrbit(), 1))).toMatchObject({ballX: 16, ballY: 5});
});

test("lets a miss fall below the paddle before using a life and resetting to center", () => {
  const playing = {...serveOrbit(startOrbit()), ballX: 0, horizontal: 0, vertical: 1, streak: 2, score: 50} as const;
  const alongside = stepOrbit(playing);
  expect(alongside).toMatchObject({ballY: 6, lives: 3, phase: "playing"});
  const below = stepOrbit(alongside);
  expect(below).toMatchObject({ballY: 7, lives: 3, phase: "playing"});
  expect(pixel(alongside, 21, 95)).toEqual([255, 126, 90]);
  expect(pixel(below, 21, 100)).toEqual([255, 126, 90]);
  expect(orbitFrame(below)[9]?.[3]).toBe("o");
  const ready = stepOrbit(below);
  expect(ready).toMatchObject({ballX: 15, ballY: 3, phase: "ready", lives: 2, streak: 0, score: 50});
  expect(orbitFrame(ready)[5]?.[18]).toBe("o");
  expect(orbitFrame(ready).at(-1)).toBe("Missed! Space serve  S sound off");
  expect(stepOrbit(ready)).toBe(ready);
  expect(serveOrbit(moveOrbit(ready, -1))).toMatchObject({ballX: 15, ballY: 3, phase: "playing"});
});

test("ends the game on the last miss and holds the centered ball until restart", () => {
  const lose = (state: ReturnType<typeof startOrbit>) => stepOrbit({...serveOrbit(state), ballY: 7, vertical: 1});
  const first = lose({...startOrbit(), streak: 2});
  expect(first).toMatchObject({phase: "ready", lives: 2, streak: 0});
  expect(stepOrbit(first)).toBe(first);
  const state = lose(lose(first));
  expect(state).toMatchObject({ballX: 15, ballY: 3, phase: "over", lives: 0});
  expect(serveOrbit(state)).toBe(state);
  expect(stepOrbit(state)).toBe(state);
  expect(orbitFrame(state).at(-1)).toBe("Game over  S sound off");
});

test("draws at absolute screen coordinates without scrolling", () => {
  expect(terminal.openScreen).toBe(`${ESC}?1049h${ESC}2J${ESC}H${ESC}?25l`);
  expect(terminal.drawRows(["one", "two"], 4, 7)).toBe(`${ESC}4;7H${ESC}Kone${ESC}5;7H${ESC}Ktwo`);
  expect(terminal.closeScreen).toBe(`${ESC}?1049l${ESC}?25h`);
});

test("centers the largest fitting court and keeps small terminals playable", () => {
  expect(orbitLayout(80, 24)).toEqual({scale: 2, columns: 68, rows: 21, top: 2, left: 7});
  expect(orbitLayout(120, 36)).toEqual({scale: 3, columns: 99, rows: 29, top: 4, left: 11});
  expect(orbitLayout(160, 48)).toEqual({scale: 4, columns: 130, rows: 37, top: 6, left: 16});
  expect(orbitLayout(40, 15)).toEqual({scale: 1, columns: 37, rows: 13, top: 2, left: 2});
  expect(orbitLayout(80, 12)).toBeUndefined();
  expect(orbitLayout(undefined, 24)).toBeUndefined();
  expect(orbitLayout(80, undefined)).toBeUndefined();
});

test("enlarges the text court with one ball, one star and a continuous paddle", () => {
  const frame = orbitFrame(startOrbit(), undefined, false, 2);
  const body = frame.slice(2, -3).join("");
  expect(frame).toHaveLength(21);
  expect(body.match(/o/gu)).toHaveLength(1);
  expect(body.match(/\*/gu)).toHaveLength(1);
  expect(body).toContain("[========]");
});
