import type { StreamTextKind } from "@/lib/api/turns";

// Reasoning and the first burst have no Markdown commit measurement yet.
const UNMEASURED_INTERVAL_MS = 50;
// Aim to spend a quarter of the interval rendering. At the browser's 50 ms
// long-task threshold this reaches the previous 200 ms burst cadence.
const RENDER_SHARE = 0.25;
const MAX_RENDER_INTERVAL_MS = 200;
// not a limit: past it the page draws at once
export const MAX_PENDING_CHARS = 64 * 1024;

export type ReplyDelta = {
  answer: string;
  reasoning: string;
  thinking: boolean;
};

/** Folds provider-typed text. No model markup is interpreted in the browser. */
export class ReplyStreamDecoder {
  #closed = false;
  #needsFinalReply = false;
  #publishedFirst = false;
  #answerChars = 0;
  #publishedAt = 0;
  #intervalMs = UNMEASURED_INTERVAL_MS;
  #measured = false;
  #pendingKind: StreamTextKind | null = null;
  #pending: string[] = [];
  #pendingChars = 0;
  #renderTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(private readonly onDelta: (delta: ReplyDelta) => void) {}

  get needsFinalReply(): boolean {
    return this.#needsFinalReply;
  }

  answerRendered(length: number): void {
    // React can skip intermediate answers or mount the same answer twice.
    if (length === 0 || length !== this.#answerChars || this.#measured) return;
    this.#measured = true;
    const elapsed = performance.now() - this.#publishedAt;
    this.#intervalMs = Math.min(MAX_RENDER_INTERVAL_MS, elapsed / RENDER_SHARE);
    // The next batch may already be waiting when React commits this one.
    if (this.#pendingKind === "answer" && this.#renderTimer !== null) {
      clearTimeout(this.#renderTimer);
      this.#scheduleAnswer();
    }
  }

  markGap(): void {
    this.#needsFinalReply = true;
    this.#discardPending();
  }

  write(chunk: string, kind: StreamTextKind): void {
    if (this.#closed || this.#needsFinalReply || chunk.length === 0) return;
    if (this.#pendingKind !== null && this.#pendingKind !== kind) this.#flushPending();
    if (!this.#publishedFirst || (kind === "answer" && this.#answerChars === 0)) {
      this.#publishedFirst = true;
      this.#emit(chunk, kind);
      return;
    }
    this.#pendingKind = kind;
    this.#pending.push(chunk);
    this.#pendingChars += chunk.length;
    if (this.#pendingChars >= MAX_PENDING_CHARS) {
      this.#flushPending();
      return;
    }
    if (this.#renderTimer !== null) return;
    if (kind === "answer") this.#scheduleAnswer();
    else this.#renderTimer = setTimeout(() => this.#flushPending(), UNMEASURED_INTERVAL_MS);
  }

  #scheduleAnswer(): void {
    // A sparse network batch has already waited. Yield one task to collect its frames.
    const due = this.#publishedAt + this.#intervalMs;
    this.#renderTimer = setTimeout(() => this.#flushPending(), Math.max(0, due - performance.now()));
  }

  #emit(chunk: string, kind: StreamTextKind): void {
    if (kind === "answer") {
      this.#answerChars += chunk.length;
      this.#publishedAt = performance.now();
      // A fast commit cannot predict a heavier block. Until this answer commits,
      // allow at least the unmeasured interval so new text cannot starve React.
      this.#intervalMs = Math.max(UNMEASURED_INTERVAL_MS, this.#intervalMs);
      this.#measured = false;
    }
    this.onDelta({
      answer: kind === "answer" ? chunk : "",
      reasoning: kind === "reasoning" ? chunk : "",
      thinking: kind === "reasoning",
    });
  }

  async finish(): Promise<void> {
    if (this.#closed) return;
    this.#flushPending();
    this.#closed = true;
  }

  dispose(): void {
    this.#closed = true;
    this.#discardPending();
  }

  #flushPending(): void {
    const kind = this.#pendingKind;
    if (kind === null) return;
    const chunk = this.#pending.join("");
    this.#discardPending();
    this.#emit(chunk, kind);
  }

  #discardPending(): void {
    if (this.#renderTimer !== null) clearTimeout(this.#renderTimer);
    this.#renderTimer = null;
    this.#pendingKind = null;
    this.#pending = [];
    this.#pendingChars = 0;
  }
}
