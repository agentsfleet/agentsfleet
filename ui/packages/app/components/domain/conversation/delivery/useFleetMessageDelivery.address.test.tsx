import { AssistantRuntimeProvider, MessageNotSentError, useExternalStoreRuntime, type AppendMessage, type AssistantRuntime, type ThreadMessageLike } from "@assistant-ui/react";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { useMemo } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@agentsfleet/design-system";

import { PENDING_SEND_STATE, useFleetPendingSends } from "./useFleetPendingSends";
import { useMessageDelivery } from "./useFleetMessageDelivery";
import {releaseRoute, routeOf} from "./useFleetMessageRoute";
import { RETRIED_REQUEST, RETRIED_UPLOADS } from "@/lib/chat-message-text";
import { FileAttachmentAdapter } from "@/lib/api/message-files";
import { SteerComposer } from "../composer/SteerComposer";
import { __resetPendingSendsForTests } from "@/lib/streaming/pending-sends";
import { sendMarks } from "@/lib/streaming/send-marks";
import { sendsOut } from "@/lib/streaming/sends-out";
import { RESEND_LABEL, UUID_V7 } from "@/tests/fleet-thread/steer-copy";

// A chat message that opens with `@name`, through the real ledger, the real
// lookup and steer clients and a stub daemon at the network boundary. The open
// chat is fleet A's; `agentbob` is fleet B.

const router = vi.hoisted(() => ({ push: vi.fn() }));
vi.mock("next/navigation", () => ({ useRouter: () => router, usePathname: () => `/w/${WORKSPACE}/fleets/${HERE}` }));

const WORKSPACE = "0199a801-1000-7000-8000-000000000001";
const HERE = "0199a801-1000-7000-8000-0000000000a0";
const HERE_NAME = "support-triage";
const BOB = "0199a801-1000-7000-8000-0000000000b0";
const BOB_NAME = "agentbob";
const SUBJECT = "user_address";
const TURN_ID = "0199a801-1000-7000-8000-0000000000e0";
const RECEIPT = {fleetId: BOB, fleetName: BOB_NAME, turnId: TURN_ID};
const OPTIMISTIC_ROW = "optim-1";
const LIST_ROUTE = `/live/v1/workspaces/${WORKSPACE}/fleets?`;
const BOB_LOOKUP = `${LIST_ROUTE}name=agentbob`;
const AT = "2026-11-19T00:00:00Z";
const NO_MESSAGES: ThreadMessageLike[] = [];

const network = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>();

// The daemon behind the proxy: the fleet list answers `lookup`, and every steer is admitted.
function daemon(lookup: (signal: AbortSignal | undefined) => Response | Promise<Response>): void {
  network.mockImplementation(async (url, init) => {
    if (url.startsWith(LIST_ROUTE)) return lookup(init?.signal ?? undefined);
    if (url.endsWith("/messages") && init?.method === "POST") return Response.json({ status: "accepted", turn_id: TURN_ID, replayed: false }, { status: 202 });
    throw new Error(`Unexpected request: ${url}`);
  });
}

const summary = (id: string, name: string) => ({ id, name, description: null, status: "active", created_at: AT, updated_at: AT, events_processed: "0", budget_used_nanos: "0" });
const listOf = (...items: unknown[]) => Response.json({ items, total: null, next_cursor: null });
const messagesOf = (fleetId: string) => `/live/v1/workspaces/${WORKSPACE}/fleets/${fleetId}/messages`;
const lookups = () => network.mock.calls.flatMap(([url]) => (url.startsWith(LIST_ROUTE) ? [url] : []));
const posts = () => network.mock.calls.flatMap(([url, init]) =>
  (init?.method === "POST" && typeof init.body === "string" ? [{ url, body: JSON.parse(init.body) as unknown }] : []));

function message(text: string): AppendMessage {
  return { role: "user", content: [{ type: "text", text }], createdAt: new Date(0), metadata: { custom: {} }, parentId: null, sourceId: null, runConfig: undefined };
}

// One chat's delivery over the real ledger, with the thread's paint recorded.
function useChat(fleetId: string, fleetName: string, stream: ReturnType<typeof paint>) {
  const ledger = useFleetPendingSends({ subject: SUBJECT, workspaceId: WORKSPACE, fleetId });
  const delivery = useMessageDelivery({ workspaceId: WORKSPACE, fleetId, fleetName, ...stream, writers: ledger.writers });
  return { ledger, delivery };
}

function paint() {
  return { appendOptimistic: vi.fn((_text: string, _actor: string) => OPTIMISTIC_ROW), reconcileOptimistic: vi.fn(), discardOptimistic: vi.fn() };
}

function chat(fleetId = HERE, fleetName = HERE_NAME) {
  const stream = paint();
  const hook = renderHook(({id, name}) => useChat(id, name, stream), {initialProps: {id: fleetId, name: fleetName}});
  return { hook, stream };
}

// The thread's own composer over that delivery and the file adapter, wired as FleetThread wires them.
function composer(): AssistantRuntime["thread"]["composer"] {
  const { result } = renderHook(() => {
    const { delivery } = useChat(HERE, HERE_NAME, paint());
    const attachments = useMemo(() => new FileAttachmentAdapter(), []);
    const thread = useExternalStoreRuntime({ messages: NO_MESSAGES, convertMessage: (entry: ThreadMessageLike) => entry,
      onNew: delivery.onNew, adapters: { attachments } });
    return thread;
  });
  return result.current.thread.composer;
}

async function refused(hook: ReturnType<typeof chat>["hook"], text: string): Promise<void> {
  await act(async () => {
    await expect(hook.result.current.delivery.onNew(message(text))).rejects.toBeInstanceOf(MessageNotSentError);
  });
}

function RefusalComposer() {
  const stream = useMemo(() => paint(), []);
  const {ledger, delivery} = useChat(HERE, HERE_NAME, stream);
  const runtime = useExternalStoreRuntime({messages: NO_MESSAGES, convertMessage: (row: ThreadMessageLike) => row, onNew: delivery.onNew});
  return <AssistantRuntimeProvider runtime={runtime}><TooltipProvider>
    <SteerComposer pending={ledger.pending} onResend={delivery.resend} onDismiss={delivery.dismiss}
      onRestored={delivery.noteRestored} onDraft={delivery.noteDraft} />
  </TooltipProvider></AssistantRuntimeProvider>;
}

const ended = (hook: ReturnType<typeof chat>["hook"]) => hook.result.current.ledger.writers.list().map(({ text, state }) => ({ text, state }));

beforeEach(() => {
  vi.stubGlobal("fetch", network);
});

afterEach(() => {
  cleanup();
  network.mockReset();
  router.push.mockReset();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  sendMarks.reset();
  __resetPendingSendsForTests();
});

describe("an addressed chat message", () => {
  it("delivery_sends_an_addressed_message_to_the_named_fleet", async () => {
    daemon(() => listOf(summary(BOB, BOB_NAME)));
    const { hook, stream } = chat();
    const begin = vi.spyOn(hook.result.current.ledger.writers, "begin");
    await act(() => hook.result.current.delivery.onNew(message("@agentbob retry")));
    const sent = begin.mock.calls[0]?.[0];
    // The ledger and the optimistic row keep the words as typed.
    expect(sent?.text).toBe("@agentbob retry");
    expect(stream.appendOptimistic).toHaveBeenCalledWith("@agentbob retry", expect.any(String), undefined);
    expect(lookups()).toEqual([BOB_LOOKUP]);
    expect(sent?.operationId).toMatch(UUID_V7);
    expect(posts()).toEqual([{ url: messagesOf(BOB), body: { message: "retry", operation_id: sent?.operationId, reply_to_fleet_id: HERE } }]);
    // The sending chat keeps a receipt after dropping its optimistic message.
    expect(hook.result.current.ledger.writers.list()).toEqual([]);
    expect(stream.discardOptimistic).toHaveBeenCalledExactlyOnceWith(OPTIMISTIC_ROW);
    expect(stream.reconcileOptimistic).not.toHaveBeenCalled();
    expect(hook.result.current.delivery.forwarded).toEqual(RECEIPT);
    hook.rerender({id: BOB, name: BOB_NAME});
    expect(hook.result.current.delivery.forwarded).toBeUndefined();
  });

  it("never requests a reply for a lookup that resolves to the open fleet", async () => {
    daemon(() => listOf(summary(HERE, BOB_NAME)));
    const {hook} = chat();
    await act(() => hook.result.current.delivery.onNew(message("@agentbob retry")));
    expect(posts()).toEqual([{url: messagesOf(HERE), body: {message: "retry", operation_id: expect.stringMatching(UUID_V7)}}]);
    expect(hook.result.current.delivery.forwarded).toBeUndefined();
  });

  it("keeps the original reply destination even if the open chat changes during lookup", async () => {
    const pending = Promise.withResolvers<Response>();
    daemon(() => pending.promise);
    const {hook} = chat();
    let sent: Promise<void> | undefined;
    await act(async () => {sent = hook.result.current.delivery.onNew(message("@agentbob retry"));});
    expect(lookups()).toEqual([BOB_LOOKUP]);
    hook.rerender({id: BOB, name: BOB_NAME});
    await act(async () => {
      pending.resolve(listOf(summary(BOB, BOB_NAME)));
      await sent;
    });
    expect(posts()).toEqual([{url: messagesOf(BOB), body: {message: "retry", operation_id: expect.stringMatching(UUID_V7), reply_to_fleet_id: HERE}}]);
    expect(hook.result.current.delivery.forwarded).toBeUndefined();
  });

  it("delivery_refuses_an_unknown_or_empty_address", async () => {
    daemon(() => listOf());
    const { hook, stream } = chat();
    await refused(hook, "@nobody retry");
    expect(lookups()).toEqual([`${LIST_ROUTE}name=nobody`]);
    // An address with no words after it makes no lookup.
    await refused(hook, "@agentbob");
    expect(lookups()).toHaveLength(1);
    expect(ended(hook)).toEqual([
      { text: "@nobody retry", state: PENDING_SEND_STATE.TARGET_MISSING },
      { text: "@agentbob", state: PENDING_SEND_STATE.REFUSED },
    ]);
    expect(stream.discardOptimistic).toHaveBeenCalledTimes(2);
    // A missing target restores the file together with its addressed text.
    const draft = composer();
    await act(() => draft.addAttachment(new File(["notes"], "notes.txt", { type: "text/plain" })));
    act(() => draft.setText("@agentbob look"));
    const failure = vi.spyOn(console, "error").mockImplementation(() => undefined);
    act(() => draft.send());
    await waitFor(() => expect(draft.getState().text).toBe("@agentbob look"));
    failure.mockRestore();
    expect(draft.getState().attachments).toEqual([expect.objectContaining({ name: "notes.txt", file: expect.any(File) })]);
    expect(lookups()).toHaveLength(2);
    expect(network.mock.calls.filter(([, init]) => init?.body instanceof FormData)).toEqual([]);
    expect(posts()).toEqual([]);
    expect(hook.result.current.delivery.forwarded).toBeUndefined();
  });

  it("delivery_sends_a_self_address_here", async () => {
    daemon(() => listOf(summary(BOB, BOB_NAME)));
    const { hook, stream } = chat(BOB, BOB_NAME);
    await act(() => hook.result.current.delivery.onNew(message("@agentbob retry")));
    expect(lookups()).toEqual([]);
    expect(posts()).toEqual([{ url: messagesOf(BOB), body: { message: "retry", operation_id: expect.stringMatching(UUID_V7) } }]);
    expect(stream.reconcileOptimistic).toHaveBeenCalledExactlyOnceWith(OPTIMISTIC_ROW, TURN_ID, false, null);
    expect(stream.discardOptimistic).not.toHaveBeenCalled();
    expect(hook.result.current.delivery.forwarded).toBeUndefined();
  });

  it("delivery_maps_a_failed_lookup_like_a_failed_send", async () => {
    const { hook } = chat();
    daemon(() => Response.json({ detail: "Not authenticated" }, { status: 401 }));
    await refused(hook, "@agentbob retry");
    daemon(() => Response.json({ detail: "Unavailable" }, { status: 503 }));
    await refused(hook, "@agentbob rerun");
    vi.useFakeTimers();
    // A lookup that never answers waits, and ends with the send the person cancels.
    daemon((signal) => new Promise((_resolve, reject) => {
      signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")), { once: true });
    }));
    const late = hook.result.current.delivery.onNew(message("@agentbob later")).catch((error: unknown) => error);
    await vi.advanceTimersByTimeAsync(600_000);
    expect(ended(hook).at(-1)).toEqual({ text: "@agentbob later", state: PENDING_SEND_STATE.SENDING });
    sendsOut.cancel(hook.result.current.ledger.writers.list().at(-1)?.operationId ?? "");
    expect(await late).toBeInstanceOf(MessageNotSentError);
    expect(ended(hook)).toEqual([
      { text: "@agentbob retry", state: PENDING_SEND_STATE.SESSION },
      { text: "@agentbob rerun", state: PENDING_SEND_STATE.UNKNOWN },
      { text: "@agentbob later", state: PENDING_SEND_STATE.UNKNOWN },
    ]);
    expect(lookups()).toEqual([BOB_LOOKUP, BOB_LOOKUP, BOB_LOOKUP]);
    expect(posts()).toEqual([]);
  });

  it("asks the daemon about a name longer than any fleet's, and never hands its words to the open fleet", async () => {
    const refusal = "name must be 1 to 64 lower-case letters, digits or hyphens";
    daemon(() => Response.json({
      detail: refusal, error_code: "UZ-REQ-001", user_message: "That request wasn't valid. Double-check the values you entered and try again.",
    }, { status: 400 }));
    render(<RefusalComposer />);
    const words = `@${"a".repeat(65)} delete the staging fleet`;
    const input = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message your fleet…" });
    fireEvent.change(input, { target: { value: words } });
    fireEvent.click(screen.getByRole("button", { name: /^Send$/ }));
    await screen.findByText(refusal);
    expect(screen.getByText("Message not sent.")).toBeTruthy();
    await waitFor(() => expect(input.value).toBe(words));
    expect(lookups()).toEqual([`${LIST_ROUTE}name=${"a".repeat(65)}`]);
    expect(posts()).toEqual([]);
  });

  it("retries a recipient's stored body and files locally, even after a lost receipt and reload", async () => {
    const words = "@charlie check";
    const upload = "0199a801-1000-7000-8000-0000000000f0";
    const custom = {
      [RETRIED_REQUEST]: {turnId: "failed-turn", replyToFleetId: HERE},
      [RETRIED_UPLOADS]: {ids: [upload], uploads: []},
    };
    const {hook} = chat(BOB, BOB_NAME);
    network.mockRejectedValueOnce(new Error("receipt lost"));
    await act(async () => {
      await expect(hook.result.current.delivery.onNew({...message(words), metadata: {custom}})).rejects.toBeInstanceOf(MessageNotSentError);
    });
    const [pending] = hook.result.current.ledger.writers.list();
    if (!pending) throw new Error("missing retry");
    const expected = {url: messagesOf(BOB), body: {
      message: words, operation_id: pending.operationId, upload_ids: [upload], reply_to_fleet_id: HERE,
    }};
    expect(posts()).toEqual([expected]);
    hook.unmount();
    __resetPendingSendsForTests({keepStorage: true});
    daemon(() => listOf(summary("third", "charlie")));
    const reloaded = chat(BOB, BOB_NAME);
    act(() => reloaded.hook.result.current.delivery.resend(pending.operationId));
    await waitFor(() => expect(reloaded.hook.result.current.ledger.writers.list()).toEqual([]));
    expect(lookups()).toEqual([]);
    expect(posts()).toEqual([expected, expected]);
    expect(reloaded.hook.result.current.delivery.forwarded).toBeUndefined();
    expect(reloaded.stream.reconcileOptimistic).toHaveBeenCalledWith(OPTIMISTIC_ROW, TURN_ID, false, null);
  });

  it("refuses malformed retry metadata without interpreting the saved words as a new address", async () => {
    const {hook} = chat();
    const custom = {[RETRIED_REQUEST]: {turnId: TURN_ID, replyToFleetId: "../other"}};
    await act(async () => {
      await expect(hook.result.current.delivery.onNew({...message("@agentbob check"), metadata: {custom}})).rejects.toBeInstanceOf(MessageNotSentError);
    });
    expect(network).not.toHaveBeenCalled();
  });

  it("delivery_resends_an_addressed_message_to_the_named_fleet", async () => {
    const saved: unknown[] = [];
    daemon(() => listOf(...saved));
    const { hook } = chat();
    await refused(hook, "@agentbob retry");
    const [entry] = hook.result.current.ledger.writers.list();
    if (entry === undefined) throw new Error("the refused send left no ledger entry");
    expect(entry).toMatchObject({ text: "@agentbob retry", state: PENDING_SEND_STATE.TARGET_MISSING });
    saved.push(summary(BOB, BOB_NAME));
    act(() => hook.result.current.delivery.resend(entry.operationId));
    await waitFor(() => expect(hook.result.current.delivery.forwarded).toEqual(RECEIPT));
    expect(lookups()).toEqual([BOB_LOOKUP, BOB_LOOKUP]);
    expect(posts()).toEqual([{ url: messagesOf(BOB), body: { message: "retry", operation_id: entry.operationId, reply_to_fleet_id: HERE } }]);
    expect(hook.result.current.ledger.writers.list()).toEqual([]);
    await act(() => Promise.all([hook.result.current.delivery.onNew(message("@agentbob again")),
      hook.result.current.delivery.onNew(message("Next task here"))]));
    expect(hook.result.current.delivery.forwarded).toBeUndefined();
  });

  it("keeps an acknowledged forwarding receipt when the following local send is refused", async () => {
    network.mockImplementation(async url => {
      if (url === BOB_LOOKUP) return listOf(summary(BOB, BOB_NAME));
      if (url === messagesOf(HERE)) return Response.json({detail: "Send refused"}, {status: 400});
      return Response.json({status: "accepted", turn_id: TURN_ID, replayed: false}, {status: 202});
    });
    const {hook} = chat();
    await act(async () => {
      const first = hook.result.current.delivery.onNew(message("@agentbob Please send your status"));
      const second = hook.result.current.delivery.onNew(message("Next task here")).catch((error: unknown) => error);
      await first;
      expect(await second).toBeInstanceOf(MessageNotSentError);
    });
    expect(posts()).toEqual([
      {url: messagesOf(BOB), body: {message: "Please send your status", operation_id: expect.stringMatching(UUID_V7), reply_to_fleet_id: HERE}},
      {url: messagesOf(HERE), body: {message: "Next task here", operation_id: expect.stringMatching(UUID_V7)}},
    ]);
    expect(hook.result.current.delivery.forwarded).toEqual(RECEIPT);
  });

  it("delivery_resends_to_the_fleet_the_first_attempt_resolved_even_if_the_name_moved", async () => {
    const OTHER = "0199a801-1000-7000-8000-0000000000c0";
    let saved = summary(BOB, BOB_NAME);
    network.mockImplementation(async (url, init) => {
      if (url.startsWith(LIST_ROUTE)) return listOf(saved);
      if (url.endsWith("/messages") && init?.method === "POST") {
        return Response.json({ detail: "Unavailable" }, { status: 503, headers: { "Retry-After": "0" } });
      }
      throw new Error(`Unexpected request: ${url}`);
    });
    const { hook } = chat();
    await refused(hook, "@agentbob retry");
    const [entry] = hook.result.current.ledger.writers.list();
    if (entry === undefined) throw new Error("the unconfirmed send left no ledger entry");
    expect(entry.state).toBe(PENDING_SEND_STATE.UNKNOWN);
    // The name now belongs to another fleet, and the daemon takes the retry.
    saved = summary(OTHER, BOB_NAME);
    daemon(() => listOf(saved));
    act(() => hook.result.current.delivery.resend(entry.operationId));
    await waitFor(() => expect(hook.result.current.delivery.forwarded).toEqual(RECEIPT));
    expect(lookups()).toEqual([BOB_LOOKUP]);
    const expected = {url: messagesOf(BOB), body: {message: "retry", operation_id: entry.operationId, reply_to_fleet_id: HERE}};
    expect(posts()).toEqual([expected, expected, expected]);
    expect(hook.result.current.ledger.writers.list()).toEqual([]);
  });

  it("drops a resolved address when the operator dismisses its unconfirmed send", async () => {
    network.mockImplementation(async url => url.startsWith(LIST_ROUTE)
      ? listOf(summary(BOB, BOB_NAME)) : Response.json({}, {status: 503, headers: {"Retry-After": "0"}}));
    const {hook} = chat();
    await refused(hook, "@agentbob retry");
    const [entry] = hook.result.current.ledger.writers.list();
    if (!entry) throw new Error("Expected the unconfirmed send");
    act(() => hook.result.current.delivery.dismiss(entry.operationId));
    daemon(() => listOf());
    const here = {workspaceId: WORKSPACE, fleetId: HERE, fleetName: HERE_NAME};
    const route = await routeOf(entry.text, here, entry.operationId, new AbortController().signal, false);
    releaseRoute(WORKSPACE, entry.operationId);
    expect(route).toEqual({ok: false, outcome: PENDING_SEND_STATE.TARGET_MISSING});
    expect(lookups()).toEqual([BOB_LOOKUP, BOB_LOOKUP]);
    // Only the mounted, unchanged draft can reuse that pin.
    await act(async () => hook.result.current.delivery.onNew(message(entry.text)));
    expect(posts().at(-1)).toEqual(posts()[0]);
    expect(lookups()).toHaveLength(2);
  });

  it.each([
    [404, "UZ-AGT-009", PENDING_SEND_STATE.TARGET_MISSING],
    [409, "UZ-AGT-012", PENDING_SEND_STATE.TARGET_INACTIVE],
    [503, "UZ-AGT-009", PENDING_SEND_STATE.UNKNOWN],
    [503, "UZ-AGT-012", PENDING_SEND_STATE.UNKNOWN],
    [404, "unrelated", PENDING_SEND_STATE.REFUSED],
    [409, "unrelated", PENDING_SEND_STATE.REFUSED],
  ] as const)("classifies a target refusal only from its matching status and code: %s %s", async (status, code, state) => {
    network.mockImplementation(async (url) => url.startsWith(LIST_ROUTE) ? listOf(summary(BOB, BOB_NAME))
      : Response.json({error_code: code}, {status, headers: status === 503 ? {"Retry-After": "0"} : {}}));
    const {hook} = chat();
    await refused(hook, "@agentbob Check status");
    expect(ended(hook)).toEqual([{text: "@agentbob Check status", state}]);
    expect(posts()).toHaveLength(status === 503 ? 2 : 1);
    expect(hook.result.current.delivery.forwarded).toBeUndefined();
  });

  it.each(["missing", "inactive"] as const)("names a confirmed %s target, restores the draft and retries under the same operation", async (reason) => {
    network.mockImplementation(async (url) => url.startsWith(LIST_ROUTE)
      ? listOf(...(reason === "missing" ? [] : [{...summary(BOB, BOB_NAME), status: "archived"}]))
      : Response.json({error_code: "UZ-AGT-012"}, {status: 409}));
    render(<RefusalComposer />);
    const input = screen.getByRole<HTMLTextAreaElement>("textbox", {name: "Message your fleet…"});
    fireEvent.change(input, {target: {value: "@agentbob Check status"}});
    fireEvent.click(screen.getByRole("button", {name: /^Send$/}));
    const notice = reason === "missing"
      ? "Fleet @agentbob was not found in this workspace. Check the name or choose a fleet with @, then send again."
      : "Fleet @agentbob is not active. Choose an active fleet with @, then send again.";
    await screen.findByText(notice);
    await waitFor(() => expect(input.value).toBe("@agentbob Check status"));
    const {getPendingSends} = await import("@/lib/streaming/pending-sends");
    const scope = {subject: SUBJECT, workspaceId: WORKSPACE, fleetId: HERE};
    const operation = getPendingSends(scope)[0]?.operationId;
    expect(operation).toMatch(UUID_V7);
    expect(posts()).toHaveLength(reason === "missing" ? 0 : 1);
    expect(router.push).not.toHaveBeenCalled();
    daemon(() => listOf(summary(BOB, BOB_NAME)));
    fireEvent.click(screen.getByRole("button", {name: RESEND_LABEL}));
    await waitFor(() => expect(getPendingSends(scope)).toEqual([]));
    expect(router.push).not.toHaveBeenCalled();
    expect(posts().at(-1)).toEqual({url: messagesOf(BOB), body: {message: "Check status", operation_id: operation, reply_to_fleet_id: HERE}});
    expect(lookups()).toHaveLength(reason === "missing" ? 2 : 1);
    expect(input.value).toBe("");
    expect(screen.queryByText(notice)).toBeNull();
  });

  it("routes a file-only addressed message to the named fleet", async () => {
    const api = await import("@/lib/auth/browser-api");
    using direct = vi.spyOn(api, "directFilesFetch").mockResolvedValueOnce(
      Response.json({ status: "accepted", turn_id: TURN_ID, replayed: false }, { status: 202 }),
    );
    daemon(() => listOf(summary(BOB, BOB_NAME)));
    const { hook } = chat();
    const file = new File(["pdf"], "q3.pdf", { type: "application/pdf" });
    await act(async () => {
      await hook.result.current.delivery.onNew({
        ...message("@agentbob"),
        attachments: [{ id: "att-1", type: "file", name: file.name, contentType: file.type, file, status: { type: "complete" }, content: [] }],
      });
    });
    expect(lookups()).toEqual([BOB_LOOKUP]);
    expect(direct).toHaveBeenCalledTimes(1);
    expect(direct.mock.calls[0]?.[0]).toBe(`/v1/workspaces/${WORKSPACE}/fleets/${BOB}/messages`);
    const body = direct.mock.calls[0]?.[1].body;
    const request = body instanceof FormData ? body.get("request") : null;
    if (!(request instanceof Blob)) throw new Error("Expected multipart request metadata");
    expect(JSON.parse(await request.text())).toEqual({message: "", operation_id: expect.stringMatching(UUID_V7), reply_to_fleet_id: HERE});
    expect(hook.result.current.delivery.forwarded).toEqual(RECEIPT);
  });
});
