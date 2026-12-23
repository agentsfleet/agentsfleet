import { Effect, Redacted } from "effect";
import { wsFleetTurnPath, wsFleetPath } from "../../lib/api-paths.ts";
import { isRecord, isString } from "../../lib/guards.ts";
import { isValidId } from "../../lib/id.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Output, OUTPUT_FORMAT } from "../../services/output.ts";
import { DurableTaskDetailSchema, decodeDurableTask } from "./task-read.ts";
import { renderRepository } from "./tasks.ts";

/** Read the admitted turn’s saved evidence without sending more work. */
export function readSteeredWork(workspace: string, fleet: string, turn: string,
  token: Redacted.Redacted<string>, signal?: AbortSignal, savedTurn?: Record<string, unknown>, onSaved?: (trace: unknown, reply: unknown) => void) {
  return Effect.gen(function* () {
    const output = yield* Output;
    if (output.format !== OUTPUT_FORMAT.text || signal?.aborted) return;
    const http = yield* HttpClient;
    const read = Effect.gen(function* () {
      const saved = savedTurn ?? (yield* http.request<unknown>({path: wsFleetTurnPath(workspace, fleet, turn), token, signal,
        timeoutMs: 5000}));
      if (signal?.aborted || !isRecord(saved) || saved["turn_id"] !== turn) return;
      if (savedTurn === undefined) onSaved?.(saved["tool_calls"], saved["response_text"]);
      const history = saved["durable_task_activity"];
      if (!isRecord(history) || !Array.isArray(history["items"])) return;
      let task: string | undefined;
      for (const item of history["items"].slice(-128).reverse()) {
        if (!isRecord(item) || !isRecord(item["progress"])) continue;
        const id = item["progress"]["durable_task_id"];
        if (isString(id) && isValidId(id)) { task = id; break; }
      }
      // A turn's latest selected work is the relevant saved dependency.
      if (!task) return;
      const detail = yield* http.request<unknown>({path: `${wsFleetPath(workspace, fleet)}/durable_tasks/${encodeURIComponent(task)}`,
        token, signal, timeoutMs: 5000}).pipe(Effect.flatMap(value => decodeDurableTask(DurableTaskDetailSchema, value)));
      yield* renderRepository(detail);
    });
    yield* read.pipe(Effect.catch(() => signal?.aborted ? Effect.void : output.info("Saved work details could not be refreshed. The admitted request was not resent.")));
  });
}
