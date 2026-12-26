import type { WritableStreamLike } from "./capability.ts";
import { Effect } from "effect";
import { palette } from "./palette.ts";
import { detectColorMode } from "./capability.ts";
import { REDUCED_MOTION_ENV } from "../constants/env.ts";
import { visibleLength } from "./text.ts";

// not a limit: it only paces an animation
const FRAME_MS = 110;
const FRAMES = "⠃⠉⠘⠰⢠⣀⡄⠆";
const activeStreams = new WeakMap<WritableStreamLike, (() => void) | null>();

/** Streamed activity takes the terminal line before the request has settled. */
export function clearProgress(stream: WritableStreamLike): void {
  activeStreams.get(stream)?.();
}

/** The request scope interrupts the animation before clearing its status line. */
export function startProgress(stream: WritableStreamLike, label: string, enabled: boolean, env: NodeJS.ProcessEnv = process.env) {
  return Effect.gen(function* () {
    if (!enabled || !stream.isTTY) return;
    // A command wait can contain slow requests to the same terminal. The
    // outer scope owns the line until it clears or completes.
    const claimed = yield* Effect.acquireRelease(Effect.sync(() => {
      if (activeStreams.has(stream)) return false;
      activeStreams.set(stream, null);
      return true;
    }), acquired => Effect.sync(() => { if (acquired) activeStreams.delete(stream); }));
    if (!claimed) return;
    const width = visibleLength(label) + 2;
    const fits = () => stream.columns === undefined || stream.columns > width;
    if (env[REDUCED_MOTION_ENV] || env.CI || env.TERM === "dumb" || !fits()) {
      stream.write(`${label}\n`);
      return;
    }
    const style = {env, stream, mode: detectColorMode(env, stream), warnStream: stream};
    let frameIndex = 0;
    let finished = false;
    const clear = () => {
      if (finished) return;
      finished = true;
      stream.write(fits() ? `\r${" ".repeat(width)}\r` : "\r\n");
    };
    activeStreams.set(stream, clear);
    const draw = Effect.sync(() => {
      if (finished) return;
      if (!fits()) {
        clear();
        return;
      }
      const frame = FRAMES.charAt(frameIndex);
      stream.write(`\r${palette.pulse(frame, style)} ${label}`);
      frameIndex = (frameIndex + 1) % FRAMES.length;
    });
    yield* Effect.addFinalizer(() => Effect.sync(clear));
    yield* draw;
    yield* Effect.forkScoped(Effect.repeat(Effect.sleep(FRAME_MS).pipe(Effect.andThen(draw)), {while: () => !finished}));
  });
}
