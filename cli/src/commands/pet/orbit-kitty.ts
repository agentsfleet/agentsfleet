import type { OrbitLaunchFrame } from "./orbit-launch.ts";
import { randomInt } from "node:crypto";
import { deflateSync } from "node:zlib";
import { orbitLabels, type Orbit, type OrbitLayout } from "./orbit.ts";
import { ORBIT_PIXEL_HEIGHT, ORBIT_PIXEL_WIDTH, renderOrbitPixels } from "./orbit-pixels.ts";
import { terminal, type StyleOpts } from "../../output/palette.ts";

const GRAPHICS = "\x1b_G";
const END = "\x1b\\";
const KITTY_CHUNK_SIZE = 4096;
// Supply crisp sprite edges to the terminal's image scaler at common window sizes.
const SPRITE_SCALE = 4;
const RGB_CHANNELS = 3;
const RGBA_CHANNELS = 4;
const PIXEL_WIDTH = ORBIT_PIXEL_WIDTH * SPRITE_SCALE;
const PIXEL_HEIGHT = ORBIT_PIXEL_HEIGHT * SPRITE_SCALE;
const EDGE_MASK = orbitEdgeMask();

export function createKittyOrbitRenderer() {
  const id = randomInt(1, 2 ** 32);
  const scaled = Buffer.alloc(PIXEL_WIDTH * PIXEL_HEIGHT * RGBA_CHANNELS);

  return {
    render(state: Orbit, layout: OrbitLayout, style: StyleOpts | undefined, sound: boolean, launch?: OrbitLaunchFrame, motion = true): string {
      const {scores, controls, hint} = orbitLabels(state, style, sound);
      const imageTop = layout.top + 2;
      const imageRows = layout.rows - 4;
      scaleSprites(renderOrbitPixels(state, launch, motion), scaled);
      const pixels = deflateSync(scaled, {level: 1}).toString("base64");
      const header = `a=T,i=${id},f=32,o=z,s=${PIXEL_WIDTH},v=${PIXEL_HEIGHT},c=${layout.columns},r=${imageRows},C=1,q=2`;
      let image = "";
      for (let offset = 0; offset < pixels.length; offset += KITTY_CHUNK_SIZE) {
        const end = offset + KITTY_CHUNK_SIZE;
        const chunkHeader = offset === 0 ? `${header},` : "";
        image += `${GRAPHICS}${chunkHeader}m=${Number(end < pixels.length)};${pixels.slice(offset, end)}${END}`;
      }
      return terminal.drawRows([scores, `Lives ${state.lives}`], layout.top, layout.left)
        + terminal.drawRows([controls, hint], imageTop + imageRows, layout.left)
        + terminal.cursorAt(imageTop, layout.left) + image;
    },
    clear: () => `${GRAPHICS}a=d,d=I,i=${id},q=2${END}`,
  };
}

function scaleSprites(source: Buffer, target: Buffer): void {
  let targetPixel = 0;
  let offset = 0;
  for (let y = 0; y < PIXEL_HEIGHT; y++) {
    let pixel = Math.floor(y / SPRITE_SCALE) * ORBIT_PIXEL_WIDTH * RGB_CHANNELS;
    for (let x = 0; x < ORBIT_PIXEL_WIDTH; x++, pixel += RGB_CHANNELS) {
      const red = source[pixel] ?? 0;
      const green = source[pixel + 1] ?? 0;
      const blue = source[pixel + 2] ?? 0;
      for (let copy = 0; copy < SPRITE_SCALE; copy++) {
        target[offset++] = red;
        target[offset++] = green;
        target[offset++] = blue;
        target[offset++] = EDGE_MASK[targetPixel++] ?? 0;
      }
    }
  }
}

function orbitEdgeMask(): Buffer {
  const mask = Buffer.alloc(PIXEL_WIDTH * PIXEL_HEIGHT);
  const feather = 2 * SPRITE_SCALE;
  const radius = 4 * SPRITE_SCALE;
  for (let y = 0; y < PIXEL_HEIGHT; y++) {
    const fromBottom = PIXEL_HEIGHT - y - 1;
    const vertical = Math.min(y, fromBottom);
    for (let x = 0; x < PIXEL_WIDTH; x++) {
      const horizontal = Math.min(x, PIXEL_WIDTH - x - 1);
      const corner = radius - Math.hypot(Math.max(0, radius - horizontal), Math.max(0, radius - vertical));
      const opacity = Math.min(1, y / feather, fromBottom / (2 * feather), horizontal / feather, corner / feather);
      mask[y * PIXEL_WIDTH + x] = Math.round(255 * Math.max(0, opacity));
    }
  }
  return mask;
}
