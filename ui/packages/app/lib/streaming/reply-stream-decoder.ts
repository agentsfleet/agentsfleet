import type { StreamTextKind } from "@/lib/api/turns";

// not a limit: it only paces drawing
const RENDER_INTERVAL_MS = 50;
// Aim to spend a quarter of the interval rendering. At the browser's 50 ms
// long-task threshold this reaches the previous 200 ms burst cadence.
const RENDER_SHARE = 0.25;
// not a limit: it only paces drawing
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
  #intervalMs = 0;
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
    if (length !== this.#answerChars || this.#measured) return;
    this.#measured = true;
    const elapsed = performance.now() - this.#publishedAt;
    this.#intervalMs = Math.min(MAX_RENDER_INTERVAL_MS, elapsed / RENDER_SHARE);
  }

  markGap(): void {
    this.#needsFinalReply = true;
    this.#discardPending();
  }

  write(chunk: string, kind: StreamTextKind): void {
    if (this.#closed || this.#needsFinalReply || chunk.length === 0) return;
    if (!this.#publishedFirst) {
      this.#publishedFirst = true;
      this.#emit(chunk, kind);
      return;
    }
    if (this.#pendingKind !== null && this.#pendingKind !== kind) this.#flushPending();
    this.#pendingKind = kind;
    this.#pending.push(chunk);
    this.#pendingChars += chunk.length;
    if (this.#pendingChars >= MAX_PENDING_CHARS) {
      this.#flushPending();
      return;
    }
    if (this.#renderTimer === null) {
      // Measure from the previous publish so sparse chunks keep the normal delay.
      const delay = kind === "answer"
        ? Math.max(RENDER_INTERVAL_MS, this.#publishedAt + this.#intervalMs - performance.now())
        : RENDER_INTERVAL_MS;
      this.#renderTimer = setTimeout(() => this.#flushPending(), delay);
    }
  }

  #emit(chunk: string, kind: StreamTextKind): void {
    if (kind === "answer") {
      this.#answerChars += chunk.length;
      this.#publishedAt = performance.now();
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
    if (this.#renderTimer !== null) clearTimeout(this.#renderTimer);
    this.#renderTimer = null;
    const kind = this.#pendingKind;
    if (kind === null) return;
    const chunk = this.#pending.join("");
    this.#pendingKind = null;
    this.#pending = [];
    this.#pendingChars = 0;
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
