import { randomInt } from "node:crypto";
import { deflateSync } from "node:zlib";
import { orbitLabels, type Orbit, type OrbitLayout } from "./orbit.ts";
import { ORBIT_PIXEL_HEIGHT, ORBIT_PIXEL_WIDTH, renderOrbitPixels } from "./orbit-pixels.ts";
import { terminal, type StyleOpts } from "./palette.ts";

const GRAPHICS = "\x1b_G";
const END = "\x1b\\";
const KITTY_CHUNK_SIZE = 4096;
export function createKittyOrbitRenderer() {
  const id = randomInt(1, 2 ** 32);

  return {
    render(state: Orbit, layout: OrbitLayout, style: StyleOpts | undefined, sound: boolean): string {
      const {scores, controls, hint} = orbitLabels(state, style, sound);
      const imageTop = layout.top + 2;
      const imageRows = layout.rows - 4;
      const pixels = deflateSync(renderOrbitPixels(state), {level: 1}).toString("base64");
      const header = `a=T,i=${id},f=24,o=z,s=${ORBIT_PIXEL_WIDTH},v=${ORBIT_PIXEL_HEIGHT},c=${layout.columns},r=${imageRows},C=1,q=2`;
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
