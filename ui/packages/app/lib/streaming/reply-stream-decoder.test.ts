import { afterEach, describe, expect, it, vi } from "vitest";
import { MAX_PENDING_CHARS, ReplyStreamDecoder, type ReplyDelta } from "./reply-stream-decoder";

const BURST_WRITES = 1_000;

function collect(): { decoder: ReplyStreamDecoder; deltas: ReplyDelta[] } {
  const deltas: ReplyDelta[] = [];
  return { decoder: new ReplyStreamDecoder((delta) => deltas.push(delta)), deltas };
}

describe("ReplyStreamDecoder", () => {
  afterEach(() => vi.useRealTimers());

  it("shows the first typed text immediately and preserves kind transitions", async () => {
    vi.useFakeTimers();
    const { decoder, deltas } = collect();
    decoder.write("Use `<div>` and Vec<String>.", "answer");
    expect(deltas[0]).toEqual({ answer: "Use `<div>` and Vec<String>.", reasoning: "", thinking: false });
    decoder.write("Consider a<b)", "reasoning");
    expect(deltas).toHaveLength(1);
    decoder.write("Done.", "answer");
    expect(deltas[1]).toEqual({ answer: "", reasoning: "Consider a<b)", thinking: true });
    await decoder.finish();
    expect(deltas[2]).toEqual({ answer: "Done.", reasoning: "", thinking: false });
    await decoder.finish();
    vi.runAllTimers();
    expect(deltas).toHaveLength(3);
    expect(decoder.needsFinalReply).toBe(false);
  });

  it("drains pending reasoning before the first answer without waiting for another batch", () => {
    vi.useFakeTimers();
    const {decoder, deltas} = collect();
    decoder.write("one", "reasoning");
    decoder.write("two", "reasoning");
    decoder.write("answer", "answer");
    expect(deltas).toEqual([
      {answer: "", reasoning: "one", thinking: true},
      {answer: "", reasoning: "two", thinking: true},
      {answer: "answer", reasoning: "", thinking: false},
    ]);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("counts time already spent waiting for more text toward the render interval", () => {
    vi.useFakeTimers();
    const {decoder, deltas} = collect();
    vi.advanceTimersByTime(100);
    decoder.answerRendered(0);
    decoder.write("a", "answer");
    vi.advanceTimersByTime(40);
    decoder.write("b", "answer");
    vi.advanceTimersByTime(9);
    expect(deltas).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(deltas[1]?.answer).toBe("b");
    vi.advanceTimersByTime(250);
    decoder.write("c", "answer");
    decoder.write("d", "answer");
    vi.advanceTimersByTime(0);
    expect(deltas[2]?.answer).toBe("cd");
  });

  it("adjusts a pending answer when the previous render finishes", () => {
    vi.useFakeTimers();
    const {decoder, deltas} = collect();
    decoder.write("a", "answer");
    decoder.write("b", "answer");
    vi.advanceTimersByTime(30);
    decoder.answerRendered(1);
    vi.advanceTimersByTime(89);
    expect(deltas).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(deltas[1]?.answer).toBe("b");
    decoder.write("c", "answer");
    vi.advanceTimersByTime(4);
    decoder.answerRendered(2);
    vi.advanceTimersByTime(11);
    expect(deltas).toHaveLength(2);
    vi.advanceTimersByTime(1);
    expect(deltas[2]?.answer).toBe("c");
  });

  it("does not carry fast pacing into an answer React has yet to commit", () => {
    vi.useFakeTimers();
    const {decoder, deltas} = collect();
    decoder.write("a", "answer");
    vi.advanceTimersByTime(1);
    decoder.answerRendered(1);
    decoder.write("b", "answer");
    vi.advanceTimersByTime(3);
    expect(deltas[1]?.answer).toBe("b");
    decoder.write("c", "answer");
    decoder.answerRendered(1);
    vi.advanceTimersByTime(49);
    expect(deltas).toHaveLength(2);
    vi.advanceTimersByTime(1);
    expect(deltas[2]?.answer).toBe("c");
  });

  it("stops accepting bytes after a transport gap or completion", async () => {
    vi.useFakeTimers();
    const { decoder, deltas } = collect();
    decoder.write("", "answer");
    expect(deltas).toEqual([]);
    decoder.write("Safe", "answer");
    decoder.write("pending", "answer");
    decoder.markGap();
    decoder.write("PRIVATE", "answer");
    await decoder.finish();
    vi.runAllTimers();
    decoder.write("late", "reasoning");
    expect(decoder.needsFinalReply).toBe(true);
    expect(deltas.map((delta) => delta.answer)).toEqual(["Safe"]);
  });

  it("drops a disposed stream", async () => {
    vi.useFakeTimers();
    const { decoder, deltas } = collect();
    decoder.write("visible", "answer");
    decoder.write("PRIVATE", "answer");
    decoder.dispose();
    decoder.write("PRIVATE", "answer");
    await decoder.finish();
    vi.runAllTimers();
    expect(deltas.map((delta) => delta.answer)).toEqual(["visible"]);
  });

  it("coalesces a burst by time without copying each growing answer", async () => {
    vi.useFakeTimers();
    const { decoder, deltas } = collect();
    decoder.write("first", "answer");
    for (let at = 0; at < BURST_WRITES; at++) decoder.write("x", "answer");
    expect(deltas).toHaveLength(1);
    vi.advanceTimersByTime(49);
    expect(deltas).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(deltas).toHaveLength(2);
    expect(deltas[1]?.answer).toBe("x".repeat(BURST_WRITES));
    await decoder.finish();
  });

  it("flushes a bounded pending burst before it can grow without limit", async () => {
    vi.useFakeTimers();
    const { decoder, deltas } = collect();
    decoder.write("first", "answer");
    decoder.write("x".repeat(MAX_PENDING_CHARS), "answer");
    expect(deltas).toHaveLength(2);
    vi.runAllTimers();
    expect(deltas).toHaveLength(2);
    await decoder.finish();
  });

  it("paces changes by the committed render, ignoring duplicate and obsolete measurements", async () => {
    vi.useFakeTimers();
    const { decoder, deltas } = collect();
    decoder.write("a", "answer");
    vi.advanceTimersByTime(30);
    decoder.answerRendered(1);
    vi.advanceTimersByTime(10);
    decoder.answerRendered(1);
    decoder.write("b", "answer");
    vi.advanceTimersByTime(79);
    expect(deltas).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(deltas[1]?.answer).toBe("b");

    // Five milliseconds of work allows a new answer every twenty milliseconds.
    vi.advanceTimersByTime(5);
    decoder.answerRendered(1);
    decoder.answerRendered(2);
    decoder.write("x".repeat(12000), "answer");
    vi.advanceTimersByTime(14);
    expect(deltas).toHaveLength(2);
    vi.advanceTimersByTime(1);
    expect(deltas).toHaveLength(3);
    vi.advanceTimersByTime(8);
    decoder.answerRendered(12002);
    decoder.write("c", "answer");
    vi.advanceTimersByTime(23);
    expect(deltas).toHaveLength(3);
    vi.advanceTimersByTime(1);
    expect(deltas[3]?.answer).toBe("c");
    await decoder.finish();
  });

  it("bounds slow renders, keeps sparse chunks responsive and drains immediately on completion", async () => {
    vi.useFakeTimers();
    const { decoder, deltas } = collect();
    decoder.write("a", "answer");
    vi.advanceTimersByTime(80);
    decoder.answerRendered(1);
    decoder.write("b", "answer");
    vi.advanceTimersByTime(119);
    expect(deltas).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(deltas[1]?.answer).toBe("b");
    vi.advanceTimersByTime(300);
    decoder.write("c", "answer");
    vi.advanceTimersByTime(0);
    expect(deltas[2]?.answer).toBe("c");
    decoder.write("d", "answer");
    await decoder.finish();
    expect(deltas[3]?.answer).toBe("d");
    expect(vi.getTimerCount()).toBe(0);
  });

  it("keeps reasoning at the ordinary cadence and discards pending text on a gap", async () => {
    vi.useFakeTimers();
    const { decoder, deltas } = collect();
    decoder.write("a", "answer");
    vi.advanceTimersByTime(60);
    decoder.answerRendered(1);
    decoder.write("last", "answer");
    decoder.write("thinking", "reasoning");
    expect(deltas[1]?.answer).toBe("last");
    vi.advanceTimersByTime(50);
    expect(deltas[2]?.reasoning).toBe("thinking");
    decoder.write("unconfirmed", "answer");
    decoder.markGap();
    vi.runAllTimers();
    await decoder.finish();
    expect(deltas).toHaveLength(3);
  });
});
