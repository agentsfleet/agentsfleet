import type { WritableStreamLike } from "../../output/capability.ts";
import type { StyleOpts } from "../../output/palette.ts";
import { StringDecoder } from "node:string_decoder";
import { ColorMode } from "../../output/capability.ts";

const ESC = "\x1b";
const END = `${ESC}\\`;
const GRAPHICS = `${ESC}_G`;
const QUERY_ID = 31;
const ATTRIBUTES = `${ESC}[?`;
const QUERY = `${GRAPHICS}i=${QUERY_ID},s=1,v=1,a=q,t=d,f=24;AAAA${END}${ESC}[c`;
const OK = `${GRAPHICS}i=${QUERY_ID};OK${END}`;

export function orbitGraphicsProbe(screen: WritableStreamLike, style?: StyleOpts) {
  const env = style?.env ?? process.env;
  if (!screen.isTTY || env.TMUX || env.STY || env.NO_COLOR
    || env.FORCE_COLOR === "0" || style?.mode === ColorMode.NONE) return undefined;

  const decision = Promise.withResolvers<boolean>();
  const decoder = new StringDecoder();
  let pending = "";
  let acknowledged = false;

  return {
    query() {
      try {screen.write(QUERY);}
      catch {decision.resolve(false);}
      return decision.promise;
    },
    keys(chunk: Buffer | string): string {
      let keys = "";
      for (const byte of typeof chunk === "string" ? chunk : decoder.write(chunk)) {
        pending += byte;
        if (GRAPHICS.startsWith(pending) || ATTRIBUTES.startsWith(pending)) continue;
        if (pending.startsWith(GRAPHICS)) {
          if (pending.endsWith(END)) {
            acknowledged ||= pending === OK;
            pending = "";
          }
          continue;
        }
        if (pending.startsWith(ATTRIBUTES)) {
          // The attributes reply follows the graphics reply and ends the probe.
          if (byte === "c") {
            decision.resolve(acknowledged);
            pending = "";
            continue;
          }
          if (byte === ";" || (byte >= "0" && byte <= "9")) continue;
        }
        if (byte === ESC) {
          keys += pending.slice(0, -1);
          pending = ESC;
        } else {
          keys += pending;
          pending = "";
        }
      }
      return keys;
    },
  };
}
