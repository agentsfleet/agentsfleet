import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { registerBrowserTokenSource, reloadBrowserApiConfig } from "@/lib/auth/browser-api";
import { FakeEventSource } from "@/tests/helpers/fake-event-source";
import { ChatConnection, CHAT_CONNECTION_STATUS } from "./chat-connection";

const enc = new TextEncoder();
const DIRECT_PATH = "/v1/workspaces/ws_1/fleets/f_1/turns/stream";

function streamResponse(chunks: string[], status = 200, keepOpen = false): Response {
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(enc.encode(chunk));
      if (!keepOpen) controller.close();
    },
  });
  return new Response(body, { status, headers: { "content-type": "text/event-stream" } });
}

describe("ChatConnection direct fetch SSE", () => {
  const fetchMock = vi.fn();
  let connection: ChatConnection | null = null;

  beforeEach(() => {
    vi.useFakeTimers();
    FakeEventSource.install();
    vi.stubGlobal("fetch", fetchMock);
    vi.stubEnv("NEXT_PUBLIC_API_URL", window.location.origin);
    vi.stubEnv("NEXT_PUBLIC_APP_URL", window.location.origin);
    reloadBrowserApiConfig();
  });

  afterEach(() => {
    connection?.close();
    connection = null;
    registerBrowserTokenSource(null);
    fetchMock.mockReset();
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
    reloadBrowserApiConfig();
    FakeEventSource.uninstall();
    vi.useRealTimers();
  });

  it("streams frames over direct fetch with Bearer auth, 401 refresh, and EOF reconnect", async () => {
    const getToken = vi.fn(async (opts?: { skipCache?: boolean }) => (opts?.skipCache ? "jwt_fresh" : "jwt_old"));
    registerBrowserTokenSource(getToken);
    fetchMock
      .mockResolvedValueOnce(new Response(null, { status: 401 }))
      .mockResolvedValueOnce(
        streamResponse([
          'event: hello\ndata: {"keep_alive_ms":15000}\n\n',
          'event: heartbeat\ndata: {"kind":"heartbeat"}\n\n',
          "data: raw-default\n\n",
        ]),
      )
      .mockResolvedValueOnce(streamResponse(['event: heartbeat\ndata: {}\n\n'], 200, true));

    const callbacks = {
      onFrame: vi.fn(() => true),
      onOpen: vi.fn(),
      onInterrupted: vi.fn(),
      onStatus: vi.fn(),
      onHeartbeat: vi.fn(),
    };
    connection = new ChatConnection({
      url: `/live${DIRECT_PATH}`,
      directPath: DIRECT_PATH,
      events: ["hello", FRAME_KIND.ACCESS_REVOKED],
      ...callbacks,
    });
    connection.start();

    await vi.advanceTimersByTimeAsync(0);
    expect(FakeEventSource.instances).toHaveLength(0);
    expect(getToken.mock.calls).toEqual([[undefined], [{ skipCache: true }]]);
    expect(callbacks.onOpen).toHaveBeenCalledWith(false);
    expect(callbacks.onFrame.mock.calls).toEqual([
      ["hello", '{"keep_alive_ms":15000}'],
      ["message", "raw-default"],
    ]);
    expect(callbacks.onHeartbeat).toHaveBeenCalledOnce();
    expect(callbacks.onInterrupted).toHaveBeenCalledOnce();

    await vi.advanceTimersByTimeAsync(2_000);
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(callbacks.onOpen).toHaveBeenLastCalledWith(true);
    expect(callbacks.onStatus).toHaveBeenLastCalledWith(CHAT_CONNECTION_STATUS.LIVE);
  });

  it("transitions immediately to REVOKED on 403 without retrying", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 403 }));
    const onFrame = vi.fn(() => false);
    const onStatus = vi.fn();

    connection = new ChatConnection({
      url: "/live/stream",
      directPath: DIRECT_PATH,
      events: [FRAME_KIND.ACCESS_REVOKED],
      onFrame,
      onOpen: vi.fn(),
      onInterrupted: vi.fn(),
      onStatus,
    });
    connection.start();

    await vi.advanceTimersByTimeAsync(0);
    expect(onFrame).toHaveBeenCalledWith(FRAME_KIND.ACCESS_REVOKED, "");
    expect(onStatus).toHaveBeenLastCalledWith(CHAT_CONNECTION_STATUS.REVOKED);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("honors Retry-After on 503 and falls back to EventSource when signed out", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    fetchMock
      .mockResolvedValueOnce(new Response(null, { status: 503, headers: { "retry-after": "7" } }))
      .mockResolvedValueOnce(streamResponse(['event: heartbeat\ndata: {}\n\n'], 200, true));

    connection = new ChatConnection({
      url: "/live/stream",
      directPath: DIRECT_PATH,
      events: ["hello"],
      onFrame: vi.fn(() => true),
      onOpen: vi.fn(),
      onInterrupted: vi.fn(),
    });
    connection.start();

    await vi.advanceTimersByTimeAsync(6_000);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1_100);
    expect(fetchMock).toHaveBeenCalledTimes(2);
    connection.close();

    registerBrowserTokenSource(null);
    connection = new ChatConnection({
      url: "/live/stream",
      directPath: DIRECT_PATH,
      events: ["hello"],
      onFrame: vi.fn(() => true),
      onOpen: vi.fn(),
      onInterrupted: vi.fn(),
    });
    connection.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(FakeEventSource.instances).toHaveLength(1);
  });

  it("recovers across fetch errors, Retry-After variants, unlisted events, and mid-stream failures", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    let emitted = false;
    const failingStream = new Response(
      new ReadableStream<Uint8Array>({
        pull(controller) {
          if (!emitted) {
            emitted = true;
            controller.enqueue(enc.encode('event: unlisted\ndata: ignored\n\n'));
            return;
          }
          controller.error(new Error("socket reset"));
        },
      }),
      { status: 200 },
    );
    fetchMock
      .mockRejectedValueOnce(new Error("network down"))
      .mockResolvedValueOnce(new Response(null, { status: 503 }))
      .mockResolvedValueOnce(new Response(null, { status: 503, headers: { "retry-after": "bad" } }))
      .mockResolvedValueOnce(new Response(null, { status: 500 }))
      .mockResolvedValueOnce(failingStream)
      .mockResolvedValueOnce(streamResponse(['event: heartbeat\ndata: {}\n\n'], 200, true));

    const onFrame = vi.fn(() => true);
    connection = new ChatConnection({
      url: "/live/stream",
      directPath: DIRECT_PATH,
      events: ["hello", FRAME_KIND.ACCESS_REVOKED],
      onFrame,
      onOpen: vi.fn(),
      onInterrupted: vi.fn(),
    });
    connection.start();

    for (const ms of [0, 3_000, 5_000, 9_000, 17_000, 33_000]) {
      await vi.advanceTimersByTimeAsync(ms);
    }
    expect(fetchMock).toHaveBeenCalledTimes(6);
    expect(onFrame).not.toHaveBeenCalled();
  });

  it("halts frame and heartbeat callbacks cleanly when closed inside handlers", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    fetchMock.mockResolvedValueOnce(
      streamResponse(['event: hello\ndata: ignore-me\n\nevent: heartbeat\ndata: {}\n\nevent: hello\ndata: after-close\n\n']),
    );
    const chunkFrames: string[] = [];
    const closeOnHeartbeat = new ChatConnection({
      url: "/live/stream",
      directPath: DIRECT_PATH,
      events: ["hello"],
      onFrame: (_name, data) => { chunkFrames.push(data); return false; },
      onOpen: vi.fn(),
      onInterrupted: vi.fn(),
      onHeartbeat: () => closeOnHeartbeat.close(),
    });
    closeOnHeartbeat.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(chunkFrames).toEqual(["ignore-me"]);

    fetchMock.mockResolvedValueOnce(new Response(null, { status: 403 }));
    const revokedStatus = vi.fn();
    const closeIn403 = new ChatConnection({
      url: "/live/stream",
      directPath: DIRECT_PATH,
      events: [FRAME_KIND.ACCESS_REVOKED],
      onFrame: () => { closeIn403.close(); return false; },
      onOpen: vi.fn(),
      onInterrupted: vi.fn(),
      onStatus: revokedStatus,
    });
    closeIn403.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(revokedStatus).not.toHaveBeenCalled();
  });

  it("cancels response streams cleanly when closed during status, in-flight fetch, or onOpen", async () => {
    registerBrowserTokenSource(async () => "jwt_1");
    fetchMock.mockResolvedValueOnce(streamResponse(['event: heartbeat\ndata: {}\n\n'], 200, true));
    const skippedHeartbeat = vi.fn();
    const closeInStatus = new ChatConnection({
      url: "/live/stream",
      directPath: DIRECT_PATH,
      events: ["hello"],
      onFrame: vi.fn(() => true),
      onOpen: vi.fn(),
      onInterrupted: vi.fn(),
      onStatus: () => closeInStatus.close(),
      onHeartbeat: skippedHeartbeat,
    });
    closeInStatus.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(skippedHeartbeat).not.toHaveBeenCalled();

    let resolvePending!: (r: Response) => void;
    fetchMock.mockImplementationOnce(() => new Promise<Response>((r) => { resolvePending = r; }));
    connection = new ChatConnection({
      url: "/live/stream",
      directPath: DIRECT_PATH,
      events: ["hello"],
      onFrame: vi.fn(() => true),
      onOpen: vi.fn(),
      onInterrupted: vi.fn(),
    });
    connection.start();
    await vi.advanceTimersByTimeAsync(0);
    connection.close();
    resolvePending(streamResponse(['event: heartbeat\ndata: {}\n\n'], 200, true));
    await vi.advanceTimersByTimeAsync(0);

    fetchMock.mockResolvedValueOnce(streamResponse(['event: heartbeat\ndata: {}\n\n'], 200, true));
    const closeInOpen = new ChatConnection({
      url: "/live/stream",
      directPath: DIRECT_PATH,
      events: ["hello"],
      onFrame: vi.fn(() => true),
      onOpen: () => closeInOpen.close(),
      onInterrupted: vi.fn(),
    });
    closeInOpen.start();
    await vi.advanceTimersByTimeAsync(0);
  });
});
