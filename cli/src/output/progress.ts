import type { WritableStreamLike } from "./capability.ts";
import { Effect } from "effect";
import { palette } from "./palette.ts";
import { detectColorMode } from "./capability.ts";
import { REDUCED_MOTION_ENV } from "../constants/env.ts";
import { visibleLength } from "./text.ts";

const FRAME_MS = 150;
const FRAMES = "⣉⢕⠶⠔⠒⠢⠤⡪";
const activeStreams = new WeakSet<WritableStreamLike>();

/** The request scope interrupts the animation before clearing its status line. */
export function startProgress(stream: WritableStreamLike, label: string, enabled: boolean, env: NodeJS.ProcessEnv = process.env) {
  return Effect.gen(function* () {
    if (!enabled || !stream.isTTY) return;
    // A command wait can contain slow requests to the same terminal. The
    // outer scope owns the line until it clears or completes.
    const claimed = yield* Effect.acquireRelease(Effect.sync(() => {
      if (activeStreams.has(stream)) return false;
      activeStreams.add(stream);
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
    let reflowed = false;
    const draw = Effect.sync(() => {
      if (reflowed) return;
      if (!fits()) {
        reflowed = true;
        stream.write("\r\n");
        return;
      }
      const frame = FRAMES.charAt(frameIndex);
      stream.write(`\r${palette.pulse(frame, style)} ${label}`);
      frameIndex = (frameIndex + 1) % FRAMES.length;
    });
    yield* Effect.addFinalizer(() => Effect.sync(() => {
      if (!reflowed) stream.write(fits() ? `\r${" ".repeat(width)}\r` : "\r\n");
    }));
    yield* draw;
    yield* Effect.forkScoped(Effect.forever(Effect.sleep(FRAME_MS).pipe(Effect.andThen(draw))));
  });
}
