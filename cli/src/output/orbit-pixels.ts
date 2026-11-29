import { orbitCourt, orbitStar, type Orbit } from "./orbit.ts";

const CELL_WIDTH = 6;
const CELL_HEIGHT = 12;
const SIDE = 18;
const CAP = 6;
const PADDLE_DROP = 9;
const LOWER_COPPER = CAP + orbitCourt.paddleRow * CELL_HEIGHT + CELL_HEIGHT / 2 + PADDLE_DROP - 3;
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
  paddleBlue: [52, 114, 223],
  paddleShadow: [29, 55, 121],
  paddleCap: [151, 202, 255],
  paddleRail: [255, 239, 199],
} as const satisfies Record<string, Rgb>;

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
      rect(pixels, x, y, brickWidth - 1, 1, accentCourse ? COLORS.copperRim : COLORS.rim);
      rect(pixels, x, y + courseHeight - 2, brickWidth - 1, 1, accentCourse ? COLORS.copperShadow : COLORS.shadow);
    }
  }
  rect(pixels, SIDE, CAP, orbitCourt.width * CELL_WIDTH, orbitCourt.height * CELL_HEIGHT, COLORS.court);
}

function drawPaddle(pixels: Buffer, collisionLeft: number, y: number): void {
  const edgeInset = 2;
  const x = collisionLeft + edgeInset;
  const width = orbitCourt.paddleWidth * CELL_WIDTH - edgeInset * 2;
  const capWidth = 5;
  rect(pixels, x + 1, y - 1, width - 2, 6, COLORS.paddleBlue);
  rect(pixels, x + 3, y + 4, width - 6, 2, COLORS.paddleShadow);
  rect(pixels, x + capWidth, y - 2, width - capWidth * 2, 2, COLORS.paddleRail);
  rect(pixels, x, y - 2, capWidth, 6, COLORS.paddleCap);
  rect(pixels, x + width - capWidth, y - 2, capWidth, 6, COLORS.paddleCap);
  rect(pixels, x + 1, y - 3, capWidth - 1, 2, COLORS.paddleRail);
  rect(pixels, x + width - capWidth, y - 3, capWidth - 1, 2, COLORS.paddleRail);
  rect(pixels, x + capWidth + 2, y + 2, width - (capWidth + 2) * 2, 1, COLORS.paddleShadow);
}

const backdrop = Buffer.alloc(ORBIT_PIXEL_WIDTH * ORBIT_PIXEL_HEIGHT * RGB_CHANNELS);
drawMasonry(backdrop);

export function renderOrbitPixels(state: Orbit): Buffer {
  const pixels = Buffer.from(backdrop);
  const xAt = (column: number) => SIDE + Math.round((column + 0.5) * CELL_WIDTH);
  const yAt = (row: number) => CAP + row * CELL_HEIGHT + CELL_HEIGHT / 2;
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
  if (state.impact?.kind === "paddle") ballY = paddleY - 5;
  if (state.impact?.kind === "ceiling") ballY = CAP + 2;
  if (fallingPast) {
    ballY = state.ballY === orbitCourt.paddleRow ? paddleY - 2 : paddleY + 7;
    rect(pixels, ballX, ballY - 6, 1, 3, COLORS.copperRim);
  }
  if (state.impact) {
    const contactY = state.impact.kind === "ceiling" ? CAP - 2 : paddleY - 3;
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
