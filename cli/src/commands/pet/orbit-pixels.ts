import type { OrbitLaunchFrame } from "./orbit-launch.ts";
import { orbitCourt, orbitStar, type Orbit } from "./orbit.ts";

const CELL_WIDTH = 6;
const CELL_HEIGHT = 12;
const SIDE = 18;
// not a limit: it only draws a picture
const CAP = 6;
const PADDLE_DROP = 13;
const ORBIT_FLOOR = CAP + orbitCourt.height * CELL_HEIGHT;
const LOWER_COPPER = ORBIT_FLOOR - CELL_HEIGHT;
export const ORBIT_PIXEL_WIDTH = orbitCourt.width * CELL_WIDTH + SIDE * 2;
export const ORBIT_PIXEL_HEIGHT = orbitCourt.height * CELL_HEIGHT + CAP * 2;
const RGB_CHANNELS = 3;

type Rgb = readonly [number, number, number];
const COLORS = {
  mortar: [18, 24, 36],
  slate: [56, 73, 96],
  stone: [69, 87, 110],
  rim: [104, 123, 145],
  shadow: [32, 43, 61],
  copper: [139, 65, 39],
  copperRim: [205, 111, 63],
  copperShadow: [81, 43, 38],
  court: [12, 17, 30],
  ball: [101, 245, 220],
  glint: [225, 255, 246],
  star: [249, 193, 75],
  miss: [255, 126, 90],
  paddleFace: [213, 71, 125],
  paddleShadow: [120, 43, 82],
  paddleCap: [255, 149, 190],
  paddleRail: [255, 220, 231],
  floorRim: [91, 147, 158],
} as const satisfies Record<string, Rgb>;
const SPARK_COLORS: readonly Rgb[] = [[255, 186, 91], [117, 250, 217], [171, 177, 255], [255, 130, 98]];

function drawLaunch(pixels: Buffer, {sparks, chips, hits}: OrbitLaunchFrame): void {
  const width = ORBIT_PIXEL_WIDTH - SIDE * 2;
  const height = ORBIT_PIXEL_HEIGHT - CAP * 2;
  const xAt = (x: number) => Math.round(SIDE + x * (width - 1));
  const yAt = (y: number) => Math.round(CAP + y * (height - 1));
  for (const hit of hits) {
    const x = xAt(hit.x);
    const y = yAt(hit.y);
    const color = SPARK_COLORS[hit.color] ?? COLORS.star;
    const radius = Math.ceil(hit.brightness * 6);
    rect(pixels, x - radius, y - radius, radius * 2, radius * 2, glow(COLORS.copperShadow, hit.brightness));
    rect(pixels, x - radius, y - 1, radius * 2, 2, glow(color, hit.brightness));
    rect(pixels, x - 1, y - radius, 2, radius * 2, glow(color, hit.brightness));
  }
  for (const spark of sparks) {
    const color = SPARK_COLORS[spark.color] ?? COLORS.star;
    const tailX = xAt(spark.tailX);
    const tailY = yAt(spark.tailY);
    const dx = xAt(spark.x) - tailX;
    const dy = yAt(spark.y) - tailY;
    const segments = Math.max(1, Math.abs(dx), Math.abs(dy));
    for (let i = 0; i <= segments; i++) {
      const along = i / segments;
      const strength = spark.brightness * (0.27 + along * 0.73);
      const x = Math.round(tailX + dx * along);
      const y = Math.round(tailY + dy * along);
      if (x < SIDE || x >= SIDE + width || y < CAP || y >= CAP + height) continue;
      const tint = glow(color, strength);
      rect(pixels, x, y, 1, 1, tint);
      if (i === segments && strength > 0.58) {
        rect(pixels, x - 1, y, 3, 1, tint);
        rect(pixels, x, y - 1, 1, 3, tint);
        rect(pixels, x, y, 1, 1, COLORS.glint);
      }
    }
  }
  for (const chip of chips) {
    const x = xAt(chip.x);
    const y = yAt(chip.y);
    if (y >= CAP + height || y < CAP) continue;
    const long = Math.cos(chip.rotation) ** 2 > 0.5;
    rect(pixels, x - 1, y - 1, long ? 4 : 2, long ? 3 : 5, glow(COLORS.rim, chip.brightness));
    rect(pixels, x - 2, y, long ? 5 : 3, long ? 2 : 4, glow(COLORS.stone, chip.brightness));
    rect(pixels, x - 1, y - 1, long ? 3 : 1, 1, glow(COLORS.copperRim, chip.brightness));
  }
}

function glow(color: Rgb, strength: number): Rgb {
  const [red, green, blue] = COLORS.court;
  return [
    Math.round(red + (color[0] - red) * strength),
    Math.round(green + (color[1] - green) * strength),
    Math.round(blue + (color[2] - blue) * strength),
  ];
}

function rect(pixels: Buffer, x: number, y: number, w: number, h: number, color: Rgb): void {
  const right = Math.min(x + w, ORBIT_PIXEL_WIDTH);
  const bottom = Math.min(y + h, ORBIT_PIXEL_HEIGHT);
  for (let row = Math.max(0, y); row < bottom; row += 1) {
    let offset = (row * ORBIT_PIXEL_WIDTH + Math.max(0, x)) * RGB_CHANNELS;
    for (let col = Math.max(0, x); col < right; col += 1) {
      pixels[offset++] = color[0];
      pixels[offset++] = color[1];
      pixels[offset++] = color[2];
    }
  }
}

function drawMasonry(pixels: Buffer): void {
  const brickWidth = 12;
  const courseHeight = 6;
  rect(pixels, 0, 0, ORBIT_PIXEL_WIDTH, ORBIT_PIXEL_HEIGHT, COLORS.mortar);
  for (let y = 0; y < ORBIT_PIXEL_HEIGHT; y += courseHeight) {
    const course = y / courseHeight;
    const accentCourse = y === LOWER_COPPER || (y < LOWER_COPPER && course % 4 === 0);
    for (let x = course % 2 === 0 ? 0 : -brickWidth / 2; x < ORBIT_PIXEL_WIDTH; x += brickWidth) {
      const stone = (course + Math.floor(x / brickWidth)) % 3 === 0 ? COLORS.stone : COLORS.slate;
      const face = accentCourse ? COLORS.copper : stone;
      rect(pixels, x, y, brickWidth - 1, courseHeight - 1, face);
      const rim = y === ORBIT_FLOOR ? COLORS.floorRim : accentCourse ? COLORS.copperRim : COLORS.rim;
      rect(pixels, x, y, brickWidth - 1, 1, rim);
      rect(pixels, x, y + courseHeight - 2, brickWidth - 1, 1, accentCourse ? COLORS.copperShadow : COLORS.shadow);
    }
  }
  rect(pixels, SIDE, CAP, orbitCourt.width * CELL_WIDTH, orbitCourt.height * CELL_HEIGHT, COLORS.court);
}

function drawSky(pixels: Buffer): void {
  const width = orbitCourt.width * CELL_WIDTH;
  for (let row = 0; row < 78; row++) {
    const strength = 1 - row / 78;
    rect(pixels, SIDE, CAP + row, width, 1, glow([32, 28, 54], strength));
  }
  for (let i = 0; i < 41; i++) {
    rect(pixels, SIDE + 3 + (i * 73) % (width - 6), CAP + 3 + (i * i * 7 + i * 13) % 72, 1, 1, [64, 72, 94]);
  }
  const x = SIDE + 28;
  const y = CAP + 22;
  for (let dy = -8; dy <= 8; dy++) {
    const half = Math.floor(Math.sqrt(64 - dy * dy));
    rect(pixels, x - half, y + dy, 2 * half + 1, 1, dy < -2 ? [66, 66, 94] : [49, 51, 75]);
  }
  for (let dx = -15; dx <= 15; dx++) {
    const ringY = y - Math.round(dx * 0.3);
    if (Math.abs(dx) > 7) rect(pixels, x + dx, ringY - 1, 1, 1, [65, 62, 87]);
    rect(pixels, x + dx, ringY + 1, 1, 1, [92, 82, 110]);
  }
}

function drawPaddle(pixels: Buffer, collisionLeft: number, y: number): void {
  const edgeInset = 2;
  const x = collisionLeft + edgeInset;
  const width = orbitCourt.paddleWidth * CELL_WIDTH - edgeInset * 2;
  rect(pixels, x, y + 1, width, 1, COLORS.paddleFace);
  rect(pixels, x + 1, y, width - 2, 1, COLORS.paddleRail);
  rect(pixels, x + 1, y + 2, width - 2, 1, COLORS.paddleShadow);
  rect(pixels, x, y + 1, 3, 1, COLORS.paddleCap);
  rect(pixels, x + width - 3, y + 1, 3, 1, COLORS.paddleCap);
}

const backdrop = Buffer.alloc(ORBIT_PIXEL_WIDTH * ORBIT_PIXEL_HEIGHT * RGB_CHANNELS);
drawMasonry(backdrop);
drawSky(backdrop);

export function renderOrbitPixels(state: Orbit, launch?: OrbitLaunchFrame, motion = true): Buffer {
  const pixels = Buffer.from(backdrop);
  if (launch !== undefined) drawLaunch(pixels, launch);
  const xAt = (column: number) => SIDE + Math.round((column + 0.5) * CELL_WIDTH);
  const yAt = (row: number) => CAP + row * CELL_HEIGHT + CELL_HEIGHT / 2;
  if (motion && state.pickup && state.pickup.ticks < 3) {
    const distance = 4 + 2 * state.pickup.ticks;
    for (let i = 0; i < 8; i++) {
      const angle = i * Math.PI / 4;
      const x = xAt(state.pickup.x) + Math.round(distance * Math.cos(angle));
      const y = yAt(state.pickup.y) + Math.round(distance * Math.sin(angle));
      rect(pixels, x, y, 1, 1, i % 2 ? COLORS.star : COLORS.glint);
    }
  }
  const star = orbitStar(state);
  const starX = xAt(star.x);
  const starY = yAt(star.y);
  rect(pixels, starX - 3, starY, 7, 1, COLORS.star);
  rect(pixels, starX, starY - 3, 1, 7, COLORS.star);
  rect(pixels, starX - 1, starY - 1, 3, 3, COLORS.star);

  const paddleX = SIDE + state.paddle * CELL_WIDTH;
  const paddleY = yAt(orbitCourt.paddleRow) + PADDLE_DROP;
  drawPaddle(pixels, paddleX, paddleY);

  const fallingPast = state.vertical === 1 && state.ballY >= orbitCourt.paddleRow;
  const ballX = xAt(state.impact?.x ?? state.ballX);
  let ballY = yAt(state.ballY) + (state.ballY === orbitCourt.paddleRow - 1 ? 4 : 0);
  if (state.impact?.kind === "paddle") ballY = paddleY - 3;
  if (state.impact?.kind === "ceiling") ballY = CAP + 2;
  if (fallingPast) {
    ballY = state.ballY === orbitCourt.paddleRow ? paddleY - 2 : ORBIT_FLOOR - 2;
    rect(pixels, ballX, ballY - 6, 1, 3, COLORS.copperRim);
  }
  if (motion && state.previousBall) {
    const fromX = xAt(state.previousBall.x);
    const fromY = yAt(state.previousBall.y);
    for (const fraction of [0.4, 0.7]) {
      const x = Math.round(fromX + (ballX - fromX) * fraction);
      const y = Math.round(fromY + (ballY - fromY) * fraction);
      rect(pixels, x, y, 1, 1, glow(fallingPast ? COLORS.miss : COLORS.ball, fraction));
    }
  }
  if (motion && state.impact) {
    const contactY = state.impact.kind === "ceiling" ? CAP - 2 : paddleY - 1;
    rect(pixels, ballX - 4, contactY, 9, 1, COLORS.star);
    rect(pixels, ballX - 5, ballY, 1, 1, COLORS.glint);
    rect(pixels, ballX + 5, ballY, 1, 1, COLORS.glint);
  }
  const ballColor = fallingPast ? COLORS.miss : COLORS.ball;
  rect(pixels, ballX - 2, ballY - 1, 5, 3, ballColor);
  rect(pixels, ballX - 1, ballY - 2, 3, 5, ballColor);
  rect(pixels, ballX - 1, ballY - 1, 2, 1, COLORS.glint);
  return pixels;
}
