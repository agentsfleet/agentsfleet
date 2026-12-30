// Real receipts from two fleets using the same relative path. Never send the
// expected digest or the first message again on the second turn.
import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";

type Call = {
  readonly name: string;
  readonly status: string;
  readonly arguments: Readonly<Record<string, unknown>>;
  readonly output_head?: string | undefined;
  readonly exit_code?: number | undefined;
};
type Receipt = {
  readonly turn_id: string;
  readonly tool_calls?: {readonly calls: readonly Call[]} | null | undefined;
};
type Started = {id: string; first: Receipt; resume: (message: string) => Promise<Receipt>};
type Start = (name: string, message: string) => Promise<Started>;

const FILE = "handoff.txt";
const COMMAND = "sha256sum " + FILE;

const READ_REQUEST = [
  "Check the existing handoff without modifying or recreating anything.",
  "First call file_read on " + FILE + ". If missing, report missing and stop.",
  'Then use run_command to execute exactly "' + COMMAND + '". Reply with the line you read.',
].join("\n");

export async function verifyWorkspaceHandoff(start: Start): Promise<void> {
  const clients = await both(["east", "west"].map(async region => {
    const marker = randomUUID();
    const client = await start("handoff-" + region + "-" + marker.slice(0, 8), writeRequest(marker));
    verify(client.first, marker, true);
    return {...client, marker};
  }));
  assert.equal(new Set(clients.map(client => client.id)).size, clients.length, "distinct fleet IDs");
  const reads = await both(clients.map(async client => {
    const result = await client.resume(READ_REQUEST);
    verify(result, client.marker, false);
    return result.turn_id;
  }));
  const turns = [...clients.map(client => client.first.turn_id), ...reads];
  assert.equal(new Set(turns).size, turns.length, "one new turn per message");
}

function writeRequest(marker: string): string {
  return [
    "Prepare a local handoff. Use only the tools below, in order, in the current directory.",
    '1. Use file_write to create ' + FILE + ' containing exactly "' + marker + '-draft" and one trailing newline.',
    '2. Use file_edit to change only "draft" to "ready". Preserve the newline.',
    '3. Use run_command to execute exactly "' + COMMAND + '". Finish without asking a question.',
  ].join("\n");
}

function verify(turn: Receipt, marker: string, writing: boolean): void {
  const calls = turn.tool_calls?.calls ?? [];
  const successes = calls.filter(call => call.status === "succeeded");
  const expected = marker + "-ready";
  const digest = createHash("sha256").update(expected + "\n").digest("hex");
  const required = writing ? ["file_write", "file_edit", "run_command"] : ["file_read", "run_command"];
  assert.deepEqual(calls.map(call => call.name), required, "unexpected tool order or extra side effects");
  assert.equal(successes.length, required.length, "every handoff tool must succeed");
  for (const call of successes) {
    if (call.name === "run_command") {
      assert.equal(call.arguments.command_line, COMMAND, "the checksum command must only read the file");
    } else {
      assert.ok([FILE, "./" + FILE, "/workspace/" + FILE].some(path => path === call.arguments.path),
        "every tool must operate on the same path");
    }
  }
  if (!writing) {
    assert.ok(successes.some(call => call.name === "file_read" && call.output_head?.includes(expected)),
      "the read must contain this fleet's own marker");
  }
  assert.ok(successes.some(call => call.name === "run_command" && call.exit_code === 0 &&
    call.output_head?.split(/\s+/u).includes(digest)), "the original file bytes must match the local digest");
}

// Wait for both arms before cleanup, even if only one failed.
async function both<T>(work: Promise<T>[]): Promise<T[]> {
  const results = await Promise.allSettled(work);
  const errors = results.flatMap(result => result.status === "rejected" ? [result.reason] : []);
  if (errors.length) throw new AggregateError(errors, "parallel fleet handoff failed");
  return results.flatMap(result => result.status === "fulfilled" ? [result.value] : []);
}
