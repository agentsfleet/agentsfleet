import { expect, it, vi } from "vitest";
import { untilAborted } from "./until-aborted";

it("answers with the work, and stops listening to the signal", async () => {
  const owner = new AbortController();
  const removed = vi.spyOn(owner.signal, "removeEventListener");
  expect(await untilAborted(owner.signal, async () => "saved")).toBe("saved");
  expect(removed).toHaveBeenCalledTimes(1);
});

it("rejects with the work's own failure", async () => {
  await expect(untilAborted(new AbortController().signal, async () => { throw new TypeError("offline"); })).rejects.toThrow(TypeError);
});

it("ends at once when the signal aborts, though the work never looks at it", async () => {
  const owner = new AbortController();
  const pending = untilAborted(owner.signal, () => new Promise<never>(() => undefined));
  owner.abort(new Error("left the page"));
  await expect(pending).rejects.toThrow("left the page");
});

it("starts nothing for a signal that already aborted", async () => {
  const owner = new AbortController();
  owner.abort();
  const work = vi.fn(async () => "late");
  await expect(untilAborted(owner.signal, work)).rejects.toMatchObject({name: "AbortError"});
  expect(work).not.toHaveBeenCalled();
});
