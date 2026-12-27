// Input service surface test. The live readline-backed implementation
// can't run against stdin/stdout inside bun:test (would block the
// runner waiting for keystrokes), so what we exercise here is the
// Service shape itself + a hand-rolled Layer.succeed fake — the same
// pattern the OAuth login tests use.

import { describe, test, expect } from "bun:test";
import { Effect } from "effect";
import { makeLive } from "../src/services/input.ts";

// A fake readline interface the createInterface seam returns. `answer`
// either resolves (typed input) or, when null, rejects (SIGINT / closed
// stdin) so we can hit the catch → null path. `closed` records the finally.
const fakeInterface = (answer: string | null) => {
  const state = { closed: false };
  const iface = {
    question: (_query: string): Promise<string> =>
      answer === null ? Promise.reject(new Error("stdin closed")) : Promise.resolve(answer),
    close: (): void => {
      state.closed = true;
    },
  };
  return { iface, state };
};

describe("makeLive — live readline body", () => {
  test("returns the resolved line and closes the interface", async () => {
    const { iface, state } = fakeInterface("verification-code");
    const live = makeLive(() => iface);
    const result = await Effect.runPromise(live.readLine("Enter code: "));
    expect(result).toBe("verification-code");
    expect(state.closed).toBe(true);
  });

  test("maps a question rejection (EOF / SIGINT) to null and still closes", async () => {
    const { iface, state } = fakeInterface(null);
    const live = makeLive(() => iface);
    const result = await Effect.runPromise(live.readLine("Enter code: "));
    expect(result).toBeNull();
    expect(state.closed).toBe(true);
  });
});
