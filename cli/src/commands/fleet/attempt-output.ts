import { Option, Schema } from "effect";
import { TOOL_CALL_KINDS } from "./tool-activity.ts";

const MAX_FENCE = "9223372036854775807";
const FENCE = Schema.String.check(Schema.isPattern(/^[1-9][0-9]{0,18}$/u),
  Schema.makeFilter((value: string) => value.length < MAX_FENCE.length || value <= MAX_FENCE));
const OUTPUT_KINDS: ReadonlySet<string> = new Set([
  "chunk", ...TOOL_CALL_KINDS,
  "context_progress", "durable_task_decision_started", "durable_task_decision_completed",
  "durable_task_transfer_progress", "run_restarted",
]);

/** One turn's live attempt; a saved completion permanently closes its output. */
export class AttemptOutput {
  #fence: string | null = null;
  #terminal = false;
  #nextChunk = 0;
  readonly #print: (line: string) => void;
  readonly #reset: () => void;

  constructor(print: (line: string) => void, reset: () => void) {
    this.#print = print;
    this.#reset = reset;
  }

  // Both answer and reasoning chunks occupy a position within the attempt.
  inSequence(payload: Record<string, unknown>): boolean {
    const {stream_seq, stream_start, stream_contiguous, text_kind, text} = payload;
    if (stream_seq === undefined && stream_start === undefined && stream_contiguous === undefined) {
      return this.#nextChunk === 0;
    }
    if (stream_seq !== this.#nextChunk || stream_start !== (this.#nextChunk === 0)
      || stream_contiguous !== true || (text_kind !== "answer" && text_kind !== "reasoning")
      || typeof text !== "string") return false;
    this.#nextChunk++;
    return true;
  }

  accept(kind: string, payload: Record<string, unknown>): boolean {
    if (this.#terminal) return false;
    if (kind === "turn_complete") this.#terminal = true;
    if (!OUTPUT_KINDS.has(kind)) return true;
    const parsed = Schema.decodeUnknownOption(FENCE)(payload["fencing_token"]);
    if (Option.isNone(parsed)) return false;
    const fence = parsed.value;
    const previous = this.#fence;
    if (previous !== null && (fence.length < previous.length
      || (fence.length === previous.length && fence < previous))) return false;
    if (previous !== fence) {
      this.#fence = fence;
      this.#nextChunk = 0;
      if (previous !== null || kind === "run_restarted") {
        this.#reset();
        this.#print("\nRun restarted\n");
      }
    }
    return kind !== "run_restarted";
  }
}
