// Exercises the real Stdin implementation (makeLive → readStreamToEnd).
// The login/auth tests inject Stdin via Layer.succeed stubs, so the live
// drain path is otherwise uncovered. Also pins the listener-cleanup
// contract: every listener is removed on settle (no MaxListeners leak).

import { describe, test, expect } from "bun:test";
import { Cause, Effect, Exit, Option } from "effect";
import { Readable } from "node:stream";
import { UnexpectedError } from "../src/errors/index.ts";
import { makeLive } from "../src/services/stdin.ts";

const readVia = (stream: Readable): Promise<string> =>
  Effect.runPromise(makeLive(stream).readAll());

describe("standard input read to the end", () => {
  test("keeps multibyte input whole", async () => {
    const stream = Readable.from(["🌱", Buffer.from("é")]);
    expect(await readVia(stream)).toBe("🌱é");
    expect(stream.listenerCount("data")).toBe(0);
  });

  test("reports an input failure without exposing its contents", async () => {
    const stream = new Readable({read() {this.destroy(new Error("private pipe contents"));}});
    const exit = await Effect.runPromiseExit(makeLive(stream).readAll());
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) {
      const error = Option.getOrNull(Cause.findErrorOption(exit.cause));
      expect(error).toBeInstanceOf(UnexpectedError);
      expect(error).toMatchObject({_tag: "UnexpectedError", detail: "Could not read standard input", suggestion: "check the input pipe and try again"});
    }
    for (const event of ["data", "end", "error"]) expect(stream.listenerCount(event)).toBe(0);
  });

  test("releases a waiting input when the caller cancels", async () => {
    const stream = new Readable({read() {}});
    const controller = new AbortController();
    const pending = Effect.runPromiseExit(makeLive(stream).readAll(), {signal: controller.signal});
    await Promise.resolve(); controller.abort();
    const exit = await pending;
    expect(Exit.isFailure(exit)).toBe(true);
    if (Exit.isFailure(exit)) expect(Cause.hasInterruptsOnly(exit.cause)).toBe(true);
    expect(stream.isPaused()).toBe(true);
    for (const event of ["data", "end", "error"]) expect(stream.listenerCount(event)).toBe(0);
    stream.destroy();
  });
});

describe("Stdin.readAll (makeLive)", () => {
  test("empty stream resolves to the empty string", async () => {
    expect(await readVia(Readable.from([] as Buffer[]))).toBe("");
  });
});
