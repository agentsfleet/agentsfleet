import { afterEach, describe, expect, it } from "bun:test";

import { composeEnv, runFleetctl, spawnFleetctl } from "./fixtures/cli.js";
import { makeStubbedStateDir } from "./fixtures/state-dir.ts";
import offeredTools from "../../../rustd/crates/runner/afr_agent/tests/golden/offered_tools.json" with { type: "json" };
import { privateToolNames, additionalToolCases, catalogToolCases, configuredToolCases, linkwardenToolCases, savedToolTrace } from "../../../tests/fixtures/fleet-tool-cases.ts";

const WORKSPACE_ID = "01910000-0000-7000-8000-000000a6e711";
const FLEET_ID = "01910000-0000-7000-8000-000000a67e57";
const TURN_ID = "01910000-0000-7000-8000-000000e1e711";
const TURN_PATH = `/v1/workspaces/${WORKSPACE_ID}/fleets/${FLEET_ID}/turns/${TURN_ID}`;
// A well-formed compact OIDC JWS: the load check refuses anything else.
const TEST_TOKEN = [
  Buffer.from(JSON.stringify({ alg: "RS256" })).toString("base64url"),
  Buffer.from(JSON.stringify({ sub: "user_streaming" })).toString("base64url"),
  "streaming_sig",
].join(".");
const STEER_COMMAND = ["fleet", "steer"] as const;
const JSON_FLAG = "--json";
const TEST_MESSAGE = "return one short acknowledgement";
const STATUS_PROCESSED = "processed";
const STATUS_FLEET_ERROR = "fleet_error";
const KIND_COMPLETE = "complete";
const CONTENT_TYPE_JSON = "application/json";
const CONTENT_TYPE_SSE = "text/event-stream";
const HTTP_ACCEPTED = 202;
const HTTP_OK = 200;
const PHASE_TIMEOUT_MS = 10_000;
const TEST_TIMEOUT_MS = 15_000;
const LIVE_CHUNK = "incremental reply observed before completion";
const UNRELATED_TURN_ID = "unrelated";
const UNRELATED_CHUNK = "another fleets reply must not print";
const FRAME = {
  received: "turn_received", gate: "gate_opened", chunk: "chunk", complete: "turn_complete",
} as const;
const encoder = new TextEncoder();
const SERVER_MODE = {
  sseTerminal: "sse_terminal",
  fallbackTerminal: "fallback_terminal",
  explicitFailure: "explicit_failure",
} as const;

type ServerMode = (typeof SERVER_MODE)[keyof typeof SERVER_MODE];

interface RequestCounts {
  messages: number;
  streams: number;
  polls: number;
  readbacks: number;
}

interface StubServer {
  readonly baseUrl: string;
  readonly counts: RequestCounts;
  stop(): Promise<void>;
}

let cleanups: Array<() => Promise<void>> = [];

afterEach(async () => {
  const pending = cleanups;
  cleanups = [];
  await Promise.all(pending.map((cleanup) => cleanup()));
});

function jsonResponse(body: unknown, status = HTTP_OK): Response {
  return Response.json(body, {
    status,
    headers: { "content-type": CONTENT_TYPE_JSON },
  });
}

function sseResponse(status: string, tool?: ReturnType<typeof savedToolTrace>["calls"][number]): Response {
  const outcome = `event: turn_complete\ndata: ${JSON.stringify({
    turn_id: TURN_ID,
    status,
  })}\n\n`;
  let completion = "";
  if (tool) {
    const {arguments: _savedArguments, duration_ms, ...receipt} = tool;
    completion = `event: tool_call_completed\ndata: ${JSON.stringify({...receipt, turn_id: TURN_ID, fencing_token: "1", ms: duration_ms})}\n\n`;
  }
  return new Response(completion + outcome, {
    status: HTTP_OK,
    headers: { "content-type": CONTENT_TYPE_SSE },
  });
}

function requestKind(pathname: string): "messages" | "stream" | "detail" | "unknown" {
  if (pathname.endsWith("/messages")) return "messages";
  if (pathname.endsWith("/turns/stream")) return "stream";
  if (pathname === TURN_PATH) return "detail";
  return "unknown";
}

function startSteerStub(mode: ServerMode, toolTrace?: ReturnType<typeof savedToolTrace>): StubServer {
  const counts: RequestCounts = { messages: 0, streams: 0, polls: 0, readbacks: 0 };
  const server = Bun.serve({
    port: 0,
    fetch(request) {
      const kind = requestKind(new URL(request.url).pathname);
      if (kind === "messages") {
        counts.messages++;
        return jsonResponse({ turn_id: TURN_ID }, HTTP_ACCEPTED);
      }
      if (kind === "stream") {
        counts.streams++;
        if (mode === SERVER_MODE.sseTerminal) return sseResponse(STATUS_PROCESSED, toolTrace?.calls[0]);
        return new Response("", {
          status: HTTP_OK,
          headers: { "content-type": CONTENT_TYPE_SSE },
        });
      }
      if (kind === "detail") {
        // A terminal SSE answer needs only one presentation read; fallback resolves status here.
        if (mode === SERVER_MODE.sseTerminal) counts.readbacks++;
        else counts.polls++;
        const status = mode === SERVER_MODE.explicitFailure
          ? STATUS_FLEET_ERROR
          : STATUS_PROCESSED;
        return jsonResponse({ turn_id: TURN_ID, status, tool_calls: toolTrace });
      }
      return jsonResponse({ error: "not found" }, 404);
    },
  });
  return {
    baseUrl: server.url.origin,
    counts,
    stop: async () => {
      await server.stop(true);
    },
  };
}

async function runSteer(mode: ServerMode, jsonMode: boolean, toolTrace?: ReturnType<typeof savedToolTrace>) {
  const server = startSteerStub(mode, toolTrace);
  cleanups.push(() => server.stop());
  const state = await makeStubbedStateDir({
    workspaceId: WORKSPACE_ID,
    token: TEST_TOKEN,
    apiUrl: server.baseUrl,
  });
  cleanups.push(() => state.cleanup());
  const env = composeEnv({
    AGENTSFLEET_API_URL: server.baseUrl,
    AGENTSFLEET_STATE_DIR: state.dir,
    NO_COLOR: "1",
  });
  const args = jsonMode
    ? [...STEER_COMMAND, FLEET_ID, TEST_MESSAGE, JSON_FLAG]
    : [...STEER_COMMAND, FLEET_ID, TEST_MESSAGE];
  return {
    result: await runFleetctl(args, { env }),
    counts: server.counts,
  };
}

// The server cannot finish until the subprocess has printed a chunk. A
// transport that buffers to EOF therefore fails at the owned deadline.
function startPhasedStub() {
  const counts: RequestCounts = { messages: 0, streams: 0, polls: 0, readbacks: 0 };
  let controller: ReadableStreamDefaultController<Uint8Array> | null = null;
  let terminalSent = false;
  const send = (kind: string, data: unknown) => {
    if (!controller) throw new Error("stream must open before the message posts");
    if (kind === FRAME.complete && typeof data === "object" && data !== null
      && "turn_id" in data && data.turn_id === TURN_ID) terminalSent = true;
    controller.enqueue(encoder.encode(`event: ${kind}\ndata: ${JSON.stringify(data)}\n\n`));
  };
  const server = Bun.serve({ port: 0, fetch(request) {
    const kind = requestKind(new URL(request.url).pathname);
    if (kind === "stream") {
      counts.streams++;
      return new Response(new ReadableStream<Uint8Array>({ start(next) {
        controller = next;
        next.enqueue(encoder.encode(": subscribed\n\n"));
      } }), { headers: { "content-type": CONTENT_TYPE_SSE } });
    }
    if (kind === "messages") {
      counts.messages++;
      send(FRAME.gate, { turn_id: TURN_ID, pending_approvals: 1 });
      send(FRAME.received, { turn_id: TURN_ID });
      send(FRAME.complete, null);
      send(FRAME.chunk, { turn_id: TURN_ID, fencing_token: "1", text_kind: "answer", text: null });
      send(FRAME.chunk, { turn_id: UNRELATED_TURN_ID, fencing_token: "1", text_kind: "answer", text: UNRELATED_CHUNK });
      send(FRAME.complete, { turn_id: UNRELATED_TURN_ID, status: STATUS_FLEET_ERROR });
      send(FRAME.chunk, { turn_id: TURN_ID, fencing_token: "1", text_kind: "answer", text: LIVE_CHUNK.slice(0, 7) });
      send(FRAME.chunk, { turn_id: TURN_ID, fencing_token: "1", text_kind: "answer", text: LIVE_CHUNK.slice(7) });
      return jsonResponse({ turn_id: TURN_ID }, HTTP_ACCEPTED);
    }
    if (kind === "detail") {
      if (terminalSent) counts.readbacks++;
      else counts.polls++;
      return jsonResponse({turn_id: TURN_ID, durable_task_activity: {items: []}});
    }
    return jsonResponse({ error: "unexpected request" }, 500);
  } });
  return { counts, send, baseUrl: server.url.origin, stop: () => server.stop(true) };
}

async function runPhasedSteer() {
  const server = startPhasedStub();
  cleanups.push(() => server.stop());
  const state = await makeStubbedStateDir({
    workspaceId: WORKSPACE_ID, token: TEST_TOKEN, apiUrl: server.baseUrl,
  });
  cleanups.push(() => state.cleanup());
  const env = composeEnv({ AGENTSFLEET_API_URL: server.baseUrl,
    AGENTSFLEET_STATE_DIR: state.dir, NO_COLOR: "1" });
  const child = spawnFleetctl([...STEER_COMMAND, FLEET_ID, TEST_MESSAGE], { env });
  child.stdin.end();
  let stdout = "";
  let stderr = "";
  const exited = new Promise<number | null>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", resolve);
  });
  child.stderr.on("data", (chunk) => { stderr += String(chunk); });
  const chunkPrinted = new Promise<void>((resolve) => {
    child.stdout.on("data", (chunk) => {
      stdout += String(chunk);
      if (stdout.includes(LIVE_CHUNK)) resolve();
    });
  });
  const timer = setTimeout(() => child.kill("SIGKILL"), PHASE_TIMEOUT_MS);
  try {
    await Promise.race([chunkPrinted, exited.then(() => {
      throw new Error(`CLI exited before the incremental chunk: ${stderr}`);
    })]);
    expect(stdout).not.toContain(STATUS_PROCESSED);
    expect(stdout).not.toContain(UNRELATED_CHUNK);
    expect(server.counts).toEqual({ messages: 1, streams: 1, polls: 0, readbacks: 0 });
    server.send(FRAME.complete, { turn_id: TURN_ID, status: STATUS_PROCESSED, final_reply: LIVE_CHUNK });
    server.send(FRAME.complete, { turn_id: TURN_ID, status: STATUS_PROCESSED });
    expect(await exited).toBe(0);
    expect(stdout.split(`${TURN_ID} ${STATUS_PROCESSED}`)).toHaveLength(2);
    expect(stdout.split(LIVE_CHUNK)).toHaveLength(2);
    expect(stdout).toContain(`Final reply:\n${LIVE_CHUNK}`);
    expect(server.counts).toEqual({ messages: 1, streams: 1, polls: 0, readbacks: 1 });
  } finally {
    clearTimeout(timer);
    if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
    await exited;
  }
}

describe("steer transport reaches a truthful terminal result", () => {
  it("prints a chunk before completion and ignores unrelated, malformed and duplicate frames",
    runPhasedSteer, TEST_TIMEOUT_MS);

  it("prints a human terminal result delivered through SSE without polling", async () => {
    const { result, counts } = await runSteer(SERVER_MODE.sseTerminal, false);

    expect(result.code).toBe(0);
    expect(result.stdout).toContain(`${TURN_ID} ${STATUS_PROCESSED}`);
    expect(counts).toEqual({ messages: 1, streams: 1, polls: 0, readbacks: 1 });
  });

  it("prints the same saved tool catalog and Linkwarden restore evidence as Fleet chat", async () => {
    const trace = savedToolTrace([...catalogToolCases, ...additionalToolCases, ...configuredToolCases, ...linkwardenToolCases]);
    const {result, counts} = await runSteer(SERVER_MODE.sseTerminal, false, trace);
    expect(result.code).toBe(0);
    expect(counts.readbacks).toBe(1);
    const toolLines = result.stdout.split("\n").filter(line => line.startsWith("[tool] "));
    const visible = new Set(trace.calls.map(call => call.name));
    const hidden = new Set<string>(privateToolNames);
    for (const tool of offeredTools) {
      expect(visible.has(tool.name)).toBe(!hidden.has(tool.name));
    }
    expect(toolLines).toEqual(trace.calls.map(call => `[tool] ${call.name} ${call.status} ${call.duration_ms}ms`));
    expect(result.stdout).toContain("[tool] shell succeeded 264ms\n1.5.0\nExit 0");
    expect(result.stdout).not.toContain('"command": "bun --version"');
    expect(result.stdout).not.toContain("\n{}\n");
    expect(result.stdout).toContain("Plan · 1/3 complete");
    expect(result.stdout).toContain("The digests match.\n  Untracked files were included.");
    expect(result.stdout).not.toContain('"agent_id":');
    for (const output of ["github is already available", "rc=6", "Exit 1", "Process running in background with process_id 67",
      "1 test passed", "CAUSE.md", "The pull request head changed during validation"]) {
      expect(result.stdout).toContain(output);
    }
  });

  it("falls back after stream loss and prints the same terminal JSON result", async () => {
    const { result, counts } = await runSteer(SERVER_MODE.fallbackTerminal, true);

    expect(result.code).toBe(0);
    const parsed = JSON.parse(result.stdout) as Record<string, unknown>;
    expect(parsed.turn_id).toBe(TURN_ID);
    expect(parsed.kind).toBe(KIND_COMPLETE);
    expect(parsed.status).toBe(STATUS_PROCESSED);
    expect(counts).toEqual({ messages: 1, streams: 1, polls: 1, readbacks: 0 });
  });

  it("reports an explicit fleet failure distinctly from a transport timeout", async () => {
    const { result, counts } = await runSteer(SERVER_MODE.explicitFailure, true);

    expect(result.code).not.toBe(0);
    expect(result.stdout).toContain(STATUS_FLEET_ERROR);
    expect(`${result.stdout}\n${result.stderr}`).not.toContain("timeout");
    expect(counts).toEqual({ messages: 1, streams: 1, polls: 1, readbacks: 0 });
  });
});
