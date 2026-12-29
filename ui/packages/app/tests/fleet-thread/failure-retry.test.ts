import { threadElement, clientUser, ev, mockStream, renderThread, postSteerMock, SUBJECT, WS, ZID, FLEET_NAME } from "./harness";
import { retryOutcomes, useRetryHistory } from "@/components/domain/conversation/thread/useRetryHistory";
import {FleetReplyMarkdown} from "@/components/domain/shared/chat/FleetMarkdown";
import {FleetThread} from "@/components/domain/conversation/thread/FleetThread";
import {createElement, type ComponentProps} from "react";
import { ACCEPTED, NOTICES_LABEL, OPERATION_ID, UNAVAILABLE, composerInput, heldRefusal, operationIdOf, send } from "./steer-helpers";
import {createEntry} from "@/lib/streaming/fleet-stream-entry";
import {applyReplyDelta} from "@/lib/streaming/fleet-stream-reply-frames";
import {setTurns} from "@/lib/streaming/fleet-stream-snapshot";
import {getPendingSends} from "@/lib/streaming/pending-sends";
import { expect, it, vi } from "vitest";
import { act, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { OUTCOME } from "@/lib/turns/turn-summary";
import { MS_PER_SECOND } from "@/lib/utils";
// Count the thread's requests to render each reply, even when memo would skip the parse.
vi.mock("@/components/domain/shared/chat/FleetMarkdown", async original => {
  const chat = await original<typeof import("@/components/domain/shared/chat/FleetMarkdown")>();
  return {...chat, FleetReplyMarkdown: vi.fn((props: ComponentProps<typeof chat.FleetReplyMarkdown>) =>
    createElement(chat.FleetReplyMarkdown, props))};
});

const RETRY = "Try again";
const REQUEST = "Check the nightly build";
const ACTOR = `steer:${SUBJECT}`;
const REPORTED_COST_NANOS = "1000000";
function failed(actor = ACTOR, requestJson: string | null = JSON.stringify({message: REQUEST}), running = false) {
  const turns = [ev({actor, role: "user", text: REQUEST, status: "fleet_error", outcome: OUTCOME.FAILED,
    reply: "I started checking.", custom: {requestJson}, tokens: null, costNanos: null, wallMs: null})];
  if (running) turns.push(ev({actor: ACTOR, role: "user", text: "Another request", status: "received", submittedAtMs: Date.now()}));
  mockStream(turns);
  return renderThread();
}

it("retries the original request through the normal delivery queue without losing its partial answer", async () => {
  postSteerMock.mockResolvedValue(ACCEPTED("retry-event"));
  failed();
  fireEvent.click(screen.getByRole("button", {name: RETRY}));
  await waitFor(() => expect(postSteerMock).toHaveBeenCalledWith(WS, ZID, REQUEST, OPERATION_ID, expect.any(AbortSignal)));
  expect(screen.getByText("I started checking.")).toBeTruthy();
});

it("keeps the recipient's saved uploads and reply destination when the body itself starts with an address", async () => {
  const origin = "0199a801-1000-7000-8000-0000000000a0";
  const uploads = ["0199a801-1000-7000-8000-0000000000f0"];
  const message = "@charlie check";
  postSteerMock.mockResolvedValue(ACCEPTED("retry-event"));
  failed(ACTOR, JSON.stringify({message, uploads, reply_to_fleet_id: origin}));
  fireEvent.click(screen.getByRole("button", {name: RETRY}));
  await waitFor(() => expect(postSteerMock).toHaveBeenCalledExactlyOnceWith(
    WS, {fleetId: ZID, openFleetId: ZID, replyToFleetId: origin}, message, OPERATION_ID, expect.any(AbortSignal), undefined, uploads,
  ));
});

it("keeps refused transcript retries out of the composer and leaves an identical draft alone on resend", async () => {
  postSteerMock.mockResolvedValueOnce(UNAVAILABLE).mockResolvedValueOnce(ACCEPTED("retry-event"));
  const view = failed();
  await act(async () => {fireEvent.click(screen.getByRole("button", {name: RETRY}));});
  view.unmount();
  renderThread();
  expect(composerInput().value).toBe("");
  fireEvent.change(composerInput(), {target: {value: REQUEST}});
  const notices = within(screen.getByRole("list", {name: NOTICES_LABEL}));
  await act(async () => {fireEvent.click(notices.getByRole("button", {name: RETRY}));});
  expect(operationIdOf(1)).toBe(operationIdOf(0));
  expect(composerInput().value).toBe(REQUEST);
});

it.each([
  {draft: REQUEST, failedRetry: false},
  {draft: "Deploy staging", failedRetry: false},
  {draft: REQUEST, failedRetry: true},
  {draft: "Deploy staging", failedRetry: true},
])("keeps the restored operation independent of a transcript retry for %j", async ({draft, failedRetry}) => {
  postSteerMock.mockResolvedValueOnce(UNAVAILABLE)
    .mockResolvedValueOnce(failedRetry ? UNAVAILABLE : ACCEPTED("historical"))
    .mockResolvedValueOnce(ACCEPTED("restored"));
  failed();
  await send(draft);
  expect(composerInput().value).toBe(draft);
  const history = within(screen.getByRole("log", {name: "Chat"}));
  await act(async () => {fireEvent.click(history.getByRole("button", {name: RETRY}));});
  expect(postSteerMock.mock.calls[1]?.[2]).toBe(REQUEST);
  expect(operationIdOf(1)).toEqual(OPERATION_ID);
  expect(operationIdOf(1)).not.toBe(operationIdOf(0));
  expect(composerInput().value).toBe(draft);
  await send(draft);
  expect(operationIdOf(2)).toBe(operationIdOf(0));
  const pending = getPendingSends({subject: SUBJECT, workspaceId: WS, fleetId: ZID});
  expect(pending.map(entry => entry.operationId)).toEqual(failedRetry ? [operationIdOf(1)] : []);
});

it("lets a pending composer send restore its identity when a transcript retry starts before the refusal", async () => {
  const held = heldRefusal();
  postSteerMock.mockResolvedValueOnce(ACCEPTED("historical")).mockResolvedValueOnce(ACCEPTED("restored"));
  failed();
  await send("Deploy staging");
  await act(async () => {fireEvent.click(screen.getByRole("button", {name: RETRY}));});
  await act(async () => {held.refuse();});
  expect(composerInput().value).toBe("Deploy staging");
  expect(postSteerMock.mock.calls[1]?.[2]).toBe(REQUEST);
  await send("Deploy staging");
  expect(operationIdOf(2)).toBe(operationIdOf(0));
});

it.each([null, "{", "{}", "null", '{"message":42}', '{"message":"  "}'])("offers no retry for unusable request metadata: %s", request => {
  failed(ACTOR, request);
  expect(screen.queryByRole("button", {name: RETRY})).toBeNull();
  expect(screen.getByText("Couldn’t complete this request")).toBeTruthy();
  expect(postSteerMock).not.toHaveBeenCalled();
});

const providerLoss = {failureLabel: "transport_loss", failureDetail: "the connection to the model provider was lost mid-turn"};
it.each([
  {actor: ACTOR, uploads: [], guidance: "Your message is saved. Retrying starts a new run.", retry: true},
  {actor: ACTOR, uploads: ["brief"], guidance: "Your message is saved. Retrying starts a new run.", retry: true},
  {actor: "continuation", uploads: [], guidance: "Send a new message to continue.", retry: false},
])("explains provider recovery for $actor with uploads $uploads", ({actor, uploads, guidance, retry}) => {
  mockStream([ev({...providerLoss, actor, role: "user", text: REQUEST, status: "fleet_error", outcome: OUTCOME.FAILED,
    custom: {requestJson: JSON.stringify({message: REQUEST, uploads})}})]);
  renderThread();
  const card = within(screen.getByRole("alert", {name: "The model connection dropped"}));
  expect(card.getByText(guidance)).toBeTruthy();
  expect(Boolean(card.queryByRole("button", {name: "Retry request"}))).toBe(retry);
  expect(card.queryByText(providerLoss.failureDetail)).toBeNull();
  fireEvent.click(card.getByRole("button", {name: "Technical details"}));
  expect(card.getByText(providerLoss.failureDetail)).toBeTruthy();
  expect(postSteerMock).not.toHaveBeenCalled();
});

it("keeps the provider cause alongside an interrupted operation while recovering the request", () => {
  mockStream([ev({...providerLoss, actor: ACTOR, role: "user", text: REQUEST, status: "fleet_error", outcome: OUTCOME.FAILED,
    tools: [{name: "apply_patch", status: "interrupted", done: true, startedAtMs: 1, ms: 50}]})]);
  renderThread();
  const card = within(screen.getByRole("alert", {name: "The model connection dropped"}));
  expect(card.getByText("Interrupted: editing files")).toBeTruthy();
  expect(card.getByText("The run ended before the reply was complete.")).toBeTruthy();
  expect(card.queryByRole("button", {name: "Retry request"})).toBeNull();
  fireEvent.click(card.getByRole("button", {name: "Technical details"}));
  expect(card.getByText(providerLoss.failureDetail)).toBeTruthy();
});

it("does not replay another user's request", () => {
  failed("steer:another-user");
  expect(screen.queryByRole("button", {name: RETRY})).toBeNull();
});

it.each([
  {actor: ACTOR, tool: {name: "run_command", status: "failed" as const, args: {command_line: "bun test"}},
    operation: "Failed: running command · bun test", canRetry: true},
  {actor: "steer:another-user", tool: {name: "apply_patch", status: "interrupted" as const},
    operation: "Interrupted: editing files", canRetry: false},
])("explains the last adverse operation and available action for $tool.name", ({actor, tool, operation, canRetry}) => {
  const id = "testing-nightly";
  mockStream([ev({id, actor, role: "user", status: "fleet_error", text: REQUEST, outcome: OUTCOME.FAILED,
    custom: {requestJson: JSON.stringify({message: REQUEST})},
    tools: [{...tool, done: true, startedAtMs: 1, ms: 500}],
  })]);
  renderThread();
  const context = document.getElementById(`fleet-failure-${id}`);
  expect(context?.classList.contains("fleet-failure-context")).toBe(true);
  const failure = within(context!);
  expect(failure.getByRole("heading", {name: "Your fleet couldn’t complete this request."})).toBeTruthy();
  expect(failure.getByText(operation)).toBeTruthy();
  expect(Boolean(failure.queryByRole("button", {name: "Retry request"}))).toBe(canRetry);
  expect(Boolean(failure.queryByText("Resend the original request to try again."))).toBe(canRetry);
  fireEvent.click(failure.getByRole("button", {name: "Technical details"}));
  expect(failure.getByText("No further details were reported.")).toBeTruthy();
});

it("leads with the runner's cause and keeps the technical classification in the disclosure", () => {
  const cause = "The test runner stopped responding";
  mockStream([ev({actor: ACTOR, role: "user", text: REQUEST, status: "fleet_error", outcome: OUTCOME.FAILED,
    custom: {requestJson: JSON.stringify({message: REQUEST, uploads: ["test-log"]})},
    failureLabel: "transport_loss", failureDetail: cause,
    tools: [{name: "run_command", args: {command_line: "bun test"}, status: "failed", done: true, startedAtMs: 1, ms: 500}],
  })]);
  renderThread();
  const failure = within(screen.getByRole("alert", {name: cause}));
  expect(failure.getByRole("heading", {name: cause})).toBeTruthy();
  expect(failure.getByText("Resend the original request to try again.")).toBeTruthy();
  expect(failure.getByRole("button", {name: "Retry request"})).toBeTruthy();
  fireEvent.click(failure.getByRole("button", {name: "Technical details"}));
  expect(failure.getByText("Reason: transport_loss")).toBeTruthy();
  expect(failure.getAllByText(cause)).toHaveLength(1);
});

it.each([
  {
    label: "caption with saved upload metadata",
    message: REQUEST,
    uploads: [{id: "one", name: "invoice.pdf", media_type: "application/pdf", size_bytes: 20}],
    requestJson: JSON.stringify({message: REQUEST, uploads: []}),
    expectedText: REQUEST,
    expectedIds: ["one"],
  },
  {
    label: "caption with ID-only uploads",
    message: REQUEST,
    uploads: [],
    requestJson: JSON.stringify({message: REQUEST, uploads: [42, "  ", "one"]}),
    expectedText: REQUEST,
    expectedIds: ["one"],
  },
  {
    label: "file-only empty caption with ID-only uploads",
    message: "",
    uploads: [],
    requestJson: JSON.stringify({message: "", uploads: ["one"]}),
    expectedText: "",
    expectedIds: ["one"],
  },
  {
    label: "file-only omitted caption with ID-only uploads",
    message: "",
    uploads: [],
    requestJson: JSON.stringify({uploads: ["one"]}),
    expectedText: "",
    expectedIds: ["one"],
  },
])("retries failed upload turns directly with saved upload_ids ($label)", async ({message, uploads, requestJson, expectedText, expectedIds}) => {
  postSteerMock.mockResolvedValue(ACCEPTED("retry-upload"));
  mockStream([ev({actor: ACTOR, role: "user", text: message, uploads, status: "fleet_error", outcome: OUTCOME.FAILED,
    custom: {requestJson}})]);
  renderThread();
  fireEvent.click(screen.getByRole("button", {name: RETRY}));
  await waitFor(() => expect(postSteerMock).toHaveBeenCalledWith(
    WS, ZID, expectedText, OPERATION_ID, expect.any(AbortSignal), undefined, expectedIds,
  ));
});

it("does not retry while the thread is already running", () => {
  failed(ACTOR, JSON.stringify({message: REQUEST}), true);
  const retry = screen.getByRole("button", {name: RETRY});
  expect(retry).toHaveProperty("disabled", true);
  fireEvent.click(retry);
  expect(postSteerMock).not.toHaveBeenCalled();
});

it("provides a fallback when no failure details were recorded", () => {
  failed();
  fireEvent.click(screen.getByRole("button", {name: "View details"}));
  expect(screen.getByText("No further details were reported.")).toBeTruthy();
});

it("keeps failure diagnostics in View details without usage figures", () => {
  const reason = "Provider refused the request";
  const detail = "The upstream model ended this request before producing an answer.";
  mockStream([ev({actor: ACTOR, role: "user", text: REQUEST, status: "fleet_error", outcome: OUTCOME.FAILED,
    custom: {requestJson: JSON.stringify({message: REQUEST})}, failureLabel: reason, failureDetail: detail,
    tokens: 120, wallMs: MS_PER_SECOND, costNanos: REPORTED_COST_NANOS})]);
  renderThread();
  expect(screen.queryByText(detail)).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: "View details"}));
  expect(screen.getByText(`Reason: ${reason}`)).toBeTruthy();
  expect(screen.getByText(detail)).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Run details"})).toBeNull();
  expect(screen.queryByText("No further details were reported.")).toBeNull();
});

it("does not offer retry before the signed-in owner is known", () => {
  clientUser.userId = null;
  failed();
  expect(screen.queryByRole("button", {name: RETRY})).toBeNull();
  expect(postSteerMock).not.toHaveBeenCalled();
});

it("keeps archived failure history readable without offering replay or a composer", () => {
  mockStream([ev({actor: ACTOR, role: "user", text: REQUEST, status: "fleet_error", outcome: OUTCOME.FAILED,
    custom: {requestJson: JSON.stringify({message: REQUEST})}})]);
  render(createElement(FleetThread, {workspaceId: WS, fleetId: ZID, senderLabel: FLEET_NAME, initial: [], archived: true, viewer: SUBJECT, senderNames: []}));
  expect(screen.getByText("Couldn’t complete this request")).toBeTruthy();
  expect(screen.queryByRole("button", {name: RETRY})).toBeNull();
  expect(screen.queryByRole("textbox", {name: "Message your fleet…"})).toBeNull();
  expect(postSteerMock).not.toHaveBeenCalled();
});

it("streams a retry without rendering earlier answers again and retires the failure only after recovery", () => {
  const failed = ev({id: "original", actor: ACTOR, role: "user", text: REQUEST, status: "fleet_error",
    reply: "Partial result", outcome: OUTCOME.FAILED});
  const history = Array.from({length: 20}, (_, i) => ev({id: `saved-${i}`, role: "assistant", actor: "fleet", reply: `Saved **result** ${i}`}));
  const retry = ev({id: "retry", actor: ACTOR, role: "user", text: REQUEST, status: "received"});
  const entry = createEntry(WS, []);
  setTurns(entry, () => [...history, failed, retry]);
  const key = JSON.stringify(["fleet-retries", WS, ZID, SUBJECT]);
  const paint = vi.mocked(FleetReplyMarkdown);
  try {
    sessionStorage.setItem(key, JSON.stringify([[failed.id, retry.id]]));
    mockStream(entry.snapshot.turns, entry.snapshot);
    const view = renderThread();
    expect(screen.getAllByText("result")).toHaveLength(history.length);
    paint.mockClear();
    for (let i = 1; i <= 20; i++) {
      setTurns(entry, prev => applyReplyDelta(prev, retry.id, {answer: "word ", reasoning: "", thinking: false}), {}, retry.id);
      mockStream(entry.snapshot.turns, entry.snapshot);
      view.rerender(threadElement());
    }
    expect(paint.mock.calls.length).toBeGreaterThan(0);
    expect(paint.mock.calls.every(([props]) => props.turnId === retry.id)).toBe(true);
    const completed = {...retry, status: "processed" as const, reply: "Final result"};
    mockStream([...history, failed, {...completed, replyRecovering: true}]);
    view.rerender(threadElement());
    expect(screen.getByRole("alert")).toBeTruthy();
    mockStream([...history, failed, completed]);
    view.rerender(threadElement());
    expect(screen.getByText("Previous attempt stopped — retried and succeeded below")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(paint.mock.calls.some(([props]) => props.turnId.startsWith("saved-"))).toBe(false);
  } finally {
    paint.mockClear();
    sessionStorage.removeItem(key);
  }
});

it("retires only an explicitly retried failure on processed, including after a reload in this tab", async () => {
  const original = ev({id: "failed-attempt", actor: ACTOR, role: "user", text: REQUEST, status: "fleet_error",
    custom: {requestJson: JSON.stringify({message: REQUEST})}, outcome: OUTCOME.FAILED});
  const identical = ev({id: "another-request", actor: ACTOR, role: "user", text: REQUEST, status: "processed", reply: "Other result."});
  mockStream([original, identical]);
  postSteerMock.mockResolvedValue(ACCEPTED("accepted-retry"));
  const view = renderThread();
  const notice = "Previous attempt stopped — retried and succeeded below";
  fireEvent.click(screen.getByRole("button", {name: RETRY}));
  await waitFor(() => expect(postSteerMock).toHaveBeenCalled());
  const retry = {...identical, id: "accepted-retry"};
  mockStream([original, identical, {...retry, status: "received"}]);
  view.rerender(threadElement());
  expect(screen.queryByText(notice)).toBeNull();
  expect(screen.getByRole("alert")).toBeTruthy();
  mockStream([original, identical, retry]);
  view.rerender(threadElement());
  expect(await screen.findByText(notice)).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
  view.unmount();
  renderThread();
  expect(await screen.findByText(notice)).toBeTruthy();
});

it("leaves one alert and one retry control when the retry also fails", async () => {
  const original = ev({id: "first-blocked", actor: ACTOR, role: "user", text: REQUEST, status: "fleet_error",
    custom: {requestJson: JSON.stringify({message: REQUEST})}, outcome: OUTCOME.FAILED});
  mockStream([original]);
  postSteerMock.mockResolvedValue(ACCEPTED("second-blocked"));
  const view = renderThread();
  fireEvent.click(screen.getByRole("button", {name: RETRY}));
  await waitFor(() => expect(postSteerMock).toHaveBeenCalled());
  mockStream([original, {...original, id: "second-blocked"}]);
  view.rerender(threadElement());
  expect(await screen.findByText("Previous attempt stopped — retried below")).toBeTruthy();
  expect(screen.getAllByRole("alert")).toHaveLength(1);
  expect(screen.getAllByRole("button", {name: RETRY})).toHaveLength(1);
});

it("keeps the latest retry failure red until that attempt also succeeds", () => {
  const first = ev({id: "one", actor: ACTOR, role: "user", text: REQUEST, status: "fleet_error"});
  const second = {...first, id: "two"};
  const third = ev({id: "three", actor: ACTOR, role: "user", text: REQUEST, status: "processed"});
  const chain: [string, string][] = [["one", "two"], ["two", "three"]];
  for (const other of [{...third, actor: "steer:other"}, {...third, replyRecovering: true}, {...third, status: "cancelled" as const}]) {
    expect([...retryOutcomes([first, second, other], chain, SUBJECT)]).toEqual([["one", "retried"]]);
  }
  expect([...retryOutcomes([first, second, third], chain, SUBJECT)]).toEqual([["two", "succeeded"], ["one", "succeeded"]]);
  expect(retryOutcomes([first, second, third], chain, null).size).toBe(0);
});

it("uses only valid retry pairs from this viewer’s fleet and tolerates blocked tab storage", () => {
  const failed = ev({id: "original", actor: ACTOR, role: "user", status: "fleet_error"});
  const done = ev({id: "done", actor: ACTOR, role: "user", status: "processed"});
  const useHistory = () => useRetryHistory(WS, "retry-test", SUBJECT, [failed, done]);
  const key = JSON.stringify(["fleet-retries", WS, "retry-test", SUBJECT]);
  for (const invalid of ["{", "null", '[["original"], [1,"done"], null]']) {
    sessionStorage.setItem(key, invalid);
    const view = renderHook(useHistory);
    expect(view.result.current.outcomes.size).toBe(0);
    view.unmount();
  }
  sessionStorage.removeItem(key);
  const blocked = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {throw new Error("blocked");});
  try {
    const view = renderHook(useHistory);
    act(() => view.result.current.accepted("original", "done"));
    expect(view.result.current.outcomes.get("original")).toBe("succeeded");
  } finally {blocked.mockRestore();}
});
