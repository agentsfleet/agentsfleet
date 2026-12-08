import type { OrbitLaunchFrame } from "./orbit-launch.ts";
import { PET_NAME } from "../../constants/pet.ts";
import { ColorMode } from "../../output/capability.ts";
import { palette, type StyleOpts } from "../../output/palette.ts";

type Direction = -1 | 1;
type Horizontal = -1 | -0.5 | 0 | 0.5 | 1;
type Phase = "ready" | "playing" | "over";
export type Orbit = {
  ballX: number;
  ballY: number;
  horizontal: Horizontal;
  vertical: Direction;
  paddle: number;
  phase: Phase;
  lives: number;
  returns: number;
  streak: number;
  score: number;
  best: number;
  target: number;
  previousBall: {x: number; y: number} | undefined;
  pickup: {x: number; y: number; ticks: number} | undefined;
  impact?: {kind: "ceiling" | "paddle"; x: number};
};

const WIDTH = 31;
const HEIGHT = 8;
const PADDLE = "[===]";
const PADDLE_CENTER = Math.floor(PADDLE.length / 2);
const PADDLE_ROW = HEIGHT - 2; // The last row lets a missed ball fall below the paddle.
const SERVE_ROW = PADDLE_ROW - 1;
const CENTER_ROW = Math.floor((HEIGHT - 1) / 2);
const CENTER_COLUMN = Math.floor(WIDTH / 2);
const PADDLE_AIM: readonly Horizontal[] = [-1, -0.5, 0, 0.5, 1];
const REFLECTED_HORIZONTAL: Record<Horizontal, Horizontal> = {[-1]: 1, [-0.5]: 0.5, 0: 0, [0.5]: -0.5, 1: -1};
const STARTING_LIVES = 3;
const POINTS_PER_RETURN = 10;
const STAR_POINTS = 50;
const RETURNS_PER_LEVEL = 4;
const LEVEL_TICK_MS = [135, 115, 95, 80] as const;
const STARS = [{x: 19, y: 1}, {x: 8, y: 3}, {x: 27, y: 2}, {x: 15, y: 4}] as const;
export const orbitCourt = {width: WIDTH, height: HEIGHT, paddleWidth: PADDLE.length, paddleRow: PADDLE_ROW} as const;

export function orbitStar(state: Orbit) {
  return STARS[state.target] ?? STARS[0];
}
const SOLID_WALL = {left: "|[]", right: "[]|"} as const;
const MORTAR_JOINT = {left: "|::", right: "::|"} as const;
const WALL_COLUMNS = SOLID_WALL.left.length + SOLID_WALL.right.length;
const HUD_ROWS = 5;
const BRICK_COURSE = "====:";
const LIVES_LABEL = "+== Lives ";
const CONTROLS = "Arrows/A/D move  R restart  Q quit";
const READY_HINT = "Space serve";
const PLAIN: StyleOpts = {mode: ColorMode.NONE};
const COMPACT_SCORE = new Intl.NumberFormat("en-US", {notation: "compact", maximumFractionDigits: 0});
export const ORBIT_COLUMNS = WIDTH + WALL_COLUMNS;
export const ORBIT_ROWS = HEIGHT + HUD_ROWS;

export type OrbitLayout = {scale: number; rows: number; columns: number; top: number; left: number};

/** Use whole-cell scaling and leave one spare column to avoid terminal autowrap. */
export function orbitLayout(columns: number | undefined, rows: number | undefined): OrbitLayout | undefined {
  if (columns === undefined || rows === undefined) return undefined;
  const scale = Math.min(Math.floor((columns - WALL_COLUMNS - 1) / WIDTH), Math.floor((rows - HUD_ROWS) / HEIGHT));
  if (scale < 1) return undefined;
  const frameRows = HEIGHT * scale + HUD_ROWS;
  const frameColumns = WIDTH * scale + WALL_COLUMNS;
  return {scale, rows: frameRows, columns: frameColumns,
    top: Math.floor((rows - frameRows) / 2) + 1, left: Math.floor((columns - frameColumns) / 2) + 1};
}

export function startOrbit(best = 0): Orbit {
  const paddle = Math.floor((WIDTH - PADDLE.length) / 2);
  return {ballX: paddle + PADDLE_CENTER, ballY: SERVE_ROW, horizontal: 1, vertical: -1,
    paddle, previousBall: undefined, pickup: undefined, phase: "ready", lives: STARTING_LIVES, returns: 0, streak: 0, score: 0, best, target: 0};
}

export function serveOrbit(state: Orbit): Orbit {
  if (state.phase !== "ready") return state;
  return {...state, phase: "playing", horizontal: 1, vertical: -1};
}

export function moveOrbit(state: Orbit, distance: Direction): Orbit {
  const paddle = Math.max(0, Math.min(WIDTH - PADDLE.length, state.paddle + distance));
  const ballX = state.phase === "ready" && state.lives === STARTING_LIVES ? paddle + PADDLE_CENTER : state.ballX;
  return {...state, paddle, ballX};
}

function levelIndex(state: Orbit): number {
  return Math.min(LEVEL_TICK_MS.length - 1, Math.floor(state.returns / RETURNS_PER_LEVEL));
}

export function orbitTickMs(state: Orbit): number {
  return LEVEL_TICK_MS[levelIndex(state)] ?? LEVEL_TICK_MS[0];
}

function points(state: Orbit, value: number): Orbit {
  const score = state.score + value;
  return {...state, score, best: Math.max(state.best, score)};
}

function paddleAim(offset: number): Horizontal | undefined {
  // Rounding includes the left half-cell edge. The right edge belongs to the last cell too.
  return offset === PADDLE.length - 0.5 ? 1 : PADDLE_AIM[Math.round(offset)];
}

function landOnPaddle(state: Orbit, contactX: number): Orbit {
  // A path that enters from the side after crossing the top can still touch the paddle.
  const contactAim = paddleAim(contactX - state.paddle);
  const horizontal = contactAim ?? paddleAim(state.ballX - state.paddle);
  if (horizontal === undefined) return state;
  const streak = state.streak + 1;
  const x = contactAim === undefined ? state.ballX : contactX;
  return points({...state, pickup: undefined, impact: {kind: "paddle", x}, horizontal, vertical: -1, returns: state.returns + 1, streak},
    POINTS_PER_RETURN * streak);
}

function reflectX(proposedX: number): number {
  const boundedX = Math.max(0, Math.min(WIDTH - 1, proposedX));
  return boundedX + (boundedX - proposedX);
}

export function stepOrbit(state: Orbit): Orbit {
  if (state.phase !== "playing") return state;
  const proposedX = state.ballX + state.horizontal;
  const ballX = reflectX(proposedX);
  const horizontal = proposedX === ballX ? state.horizontal : REFLECTED_HORIZONTAL[state.horizontal];
  const ballY = state.ballY + state.vertical;
  const {impact: _impact, ...current} = state;
  if (ballY === HEIGHT) {
    const lives = state.lives - 1;
    return {...current, previousBall: undefined, pickup: undefined, ballX: CENTER_COLUMN, ballY: CENTER_ROW, lives, streak: 0, phase: lives ? "ready" : "over"};
  }
  const next: Orbit = {...current, ballX, ballY, horizontal, vertical: ballY === 0 ? 1 : state.vertical,
    previousBall: {x: state.impact?.x ?? state.ballX, y: state.ballY},
    pickup: state.pickup && {...state.pickup, ticks: Math.min(3, state.pickup.ticks + 1)}};
  if (ballY === 0) next.impact = {kind: "ceiling", x: ballX};
  // The top of the paddle is half a cell above its row center.
  if (state.vertical === 1 && ballY === PADDLE_ROW) return landOnPaddle(next, reflectX(state.ballX + state.horizontal / 2));
  const star = orbitStar(state);
  if (Math.round(ballX) !== star.x || ballY !== star.y) return next;
  return points({...next, target: (state.target + 1) % STARS.length, pickup: {...star, ticks: 0}}, STAR_POINTS);
}

function scoreText(score: number): string {
  return score < 100_000 ? String(score).padStart(5, "0") : COMPACT_SCORE.format(score);
}

function orbitHint(state: Orbit, style: StyleOpts): string {
  if (state.phase === "over") return palette.error("Game over", style);
  if (state.phase === "ready") return state.lives === STARTING_LIVES ? READY_HINT : `Missed! ${READY_HINT}`;
  if (state.pickup) return palette.evidence(`Star collected +${STAR_POINTS}`, style);
  const rally = state.streak ? `Rally x${COMPACT_SCORE.format(state.streak)} +${COMPACT_SCORE.format(state.streak * POINTS_PER_RETURN)}` : "In play";
  return palette.success(rally, style);
}

export function orbitLabels(state: Orbit, style: StyleOpts = PLAIN, sound = false) {
  const scores = `${palette.pulse(PET_NAME, style)}  Score ${palette.evidence(scoreText(state.score), style)} Best ${palette.success(scoreText(state.best), style)}`;
  const hint = `${orbitHint(state, style)}  ${palette.accent(sound ? "S sound on" : "S sound off", style)}`;
  return {scores, controls: CONTROLS, hint};
}

export function orbitFrame(state: Orbit, style: StyleOpts = PLAIN, sound = false, scale = 1, launch?: OrbitLaunchFrame, motion = true): readonly string[] {
  const ballX = Math.round(state.ballX);
  const ballY = state.impact?.kind === "paddle" ? SERVE_ROW : state.ballY;
  const star = orbitStar(state);
  const brickWidth = WIDTH * scale + WALL_COLUMNS - 2;
  const floor = `+${BRICK_COURSE.repeat(Math.ceil(brickWidth / BRICK_COURSE.length)).slice(0, brickWidth)}+`;
  const lives = `[${"o".repeat(state.lives)}${".".repeat(STARTING_LIVES - state.lives)}]`;
  const top = palette.muted(LIVES_LABEL, style) + palette.error(lives, style)
    + palette.muted(` ${floor.slice(LIVES_LABEL.length + lives.length + 1)}`, style);
  const center = Math.floor((scale - 1) / 2);
  const cellBefore = " ".repeat(center);
  const cellAfter = " ".repeat(scale - center - 1);
  const emptyCell = " ".repeat(scale);
  const sparks = launch === undefined ? undefined : textSparks(launch, WIDTH * scale, HEIGHT * scale, style);
  const rows = Array.from({length: HEIGHT * scale}, (_, row) => {
    const y = Math.floor(row / scale);
    const wall = row % 2 === 0 ? SOLID_WALL : MORTAR_JOINT;
    const cells = Array.from({length: WIDTH}, (_, x) => {
      if (row % scale === center) {
        if (x === ballX && y === ballY) {
          const ball = state.vertical === 1 && y >= PADDLE_ROW ? palette.error : palette.pulse;
          return `${cellBefore}${ball("o", style)}${cellAfter}`;
        }
        if (x === star.x && y === star.y) return `${cellBefore}${palette.evidence("*", style)}${cellAfter}`;
        const paddleCell = y === PADDLE_ROW ? PADDLE[x - state.paddle] : undefined;
        if (paddleCell) {
          const paddle = paddleCell === "[" ? paddleCell.padEnd(scale, "=") : paddleCell.padStart(scale, "=");
          return palette.accent(paddle, style);
        }
        if (motion && state.pickup && state.pickup.ticks < 3 && Math.abs(x - state.pickup.x) + Math.abs(y - state.pickup.y) === 1 + state.pickup.ticks) {
          return cellBefore + palette.evidence("+", style) + cellAfter;
        }
        if (motion && state.previousBall && x === Math.round(state.previousBall.x) && y === state.previousBall.y) {
          return cellBefore + palette.muted(".", style) + cellAfter;
        }
        if (x >= 3 && x <= 5 && y === 2) return cellBefore + palette.muted("(-)"[x - 3], style) + cellAfter;
      }
      if (!sparks) return emptyCell;
      const offset = row * WIDTH * scale + x * scale;
      return Array.from({length: scale}, (_, col) => sparks.get(offset + col) ?? " ").join("");
    });
    return `${palette.muted(wall.left, style)}${cells.join("")}${palette.muted(wall.right, style)}`;
  });
  const {scores, controls, hint} = orbitLabels(state, style, sound);
  return [scores, top, ...rows, palette.muted(floor, style), controls, hint];
}

function textSparks(frame: OrbitLaunchFrame, width: number, height: number, style: StyleOpts): Map<number, string> {
  const sparks = new Map<number, string>();
  for (const spark of frame.sparks) {
    const x = Math.round(spark.x * (width - 1));
    const y = Math.round(spark.y * (height - 1));
    if (x < 0 || x >= width || y < 0 || y >= height) continue;
    const glyph = spark.brightness > 0.6 ? "+" : ".";
    const paint = spark.color === 0 ? palette.evidence : spark.color === 1 ? palette.pulse : palette.accent;
    sparks.set(y * width + x, paint(glyph, style));
  }
  for (const chip of frame.chips) {
    const x = Math.round(chip.x * (width - 1));
    const y = Math.round(chip.y * (height - 1));
    if (y >= 0 && y < height) sparks.set(y * width + x, palette.muted(":", style));
  }
  return sparks;
}
