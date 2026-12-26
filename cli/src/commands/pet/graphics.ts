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
// Some terminal emulators never reply to device attributes queries.
// not a limit: a terminal that says nothing only gets the plain picture
const REPLY_TIMEOUT_MS = 250;

export function orbitGraphicsProbe(screen: WritableStreamLike, style?: StyleOpts) {
  const env = style?.env ?? process.env;
  if (!screen.isTTY || env.TMUX || env.STY || env.NO_COLOR
    || env.FORCE_COLOR === "0" || style?.mode === ColorMode.NONE) return undefined;

  const decision = Promise.withResolvers<boolean>();
  const decoder = new StringDecoder();
  let pending = "";
  let acknowledged = false;
  let settled = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const resolve = (supportsGraphics: boolean) => {
    clearTimeout(timer);
    settled = true;
    pending = "";
    decision.resolve(supportsGraphics);
  };

  return {
    query() {
      timer = setTimeout(() => resolve(false), REPLY_TIMEOUT_MS);
      try {screen.write(QUERY);}
      catch {resolve(false);}
      return decision.promise;
    },
    close: () => resolve(false),
    keys(chunk: Buffer | string): string {
      const input = typeof chunk === "string" ? chunk : decoder.write(chunk);
      if (settled) return input;
      let keys = "";
      for (const byte of input) {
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
            resolve(acknowledged);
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
