import { randomInt } from "node:crypto";
import { deflateSync } from "node:zlib";
import { ORBIT_COLUMNS, ORBIT_ROWS, orbitFrame, type Orbit } from "./orbit.ts";
import { ORBIT_PIXEL_HEIGHT, ORBIT_PIXEL_WIDTH, renderOrbitPixels } from "./orbit-pixels.ts";
import { terminal, type StyleOpts } from "./palette.ts";

const GRAPHICS = "\x1b_G";
const END = "\x1b\\";
const KITTY_CHUNK_SIZE = 4096;
const IMAGE_ROWS = ORBIT_ROWS - 4;
const IMAGE_ROW_FROM_BOTTOM = ORBIT_ROWS - 2;

export function createKittyOrbitRenderer() {
  const id = randomInt(1, 2 ** 32);

  return {
    render(state: Orbit, style: StyleOpts | undefined, sound: boolean): string {
      const frame = orbitFrame(state, style, sound);
      const hud = [frame[0] ?? "", `Lives ${state.lives}`, ...Array<string>(IMAGE_ROWS).fill(""), ...frame.slice(-2)];
      const pixels = deflateSync(renderOrbitPixels(state), {level: 1}).toString("base64");
      const header = `a=T,i=${id},f=24,o=z,s=${ORBIT_PIXEL_WIDTH},v=${ORBIT_PIXEL_HEIGHT},c=${ORBIT_COLUMNS},r=${IMAGE_ROWS},C=1,q=2`;
      let image = "";
      for (let offset = 0; offset < pixels.length; offset += KITTY_CHUNK_SIZE) {
        const end = offset + KITTY_CHUNK_SIZE;
        const chunkHeader = offset === 0 ? `${header},` : "";
        image += `${GRAPHICS}${chunkHeader}m=${Number(end < pixels.length)};${pixels.slice(offset, end)}${END}`;
      }
      return terminal.repaintRows(hud) + terminal.atRowAbove(IMAGE_ROW_FROM_BOTTOM, image);
    },
    clear: () => `${GRAPHICS}a=d,d=I,i=${id},q=2${END}`,
  };
}
