import { clientUser, ev, mockStream, renderThread, postSteerMock, SUBJECT, WS, ZID, FLEET_NAME } from "./harness";
import {FleetThread} from "@/components/domain/conversation/thread/FleetThread";
import {createElement} from "react";
import { ACCEPTED, OPERATION_ID, UNAVAILABLE, composerInput, heldRefusal, operationIdOf, send } from "./steer-helpers";
import {getPendingSends} from "@/lib/streaming/pending-sends";
import { expect, it } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { OUTCOME } from "@/lib/turns/turn-summary";
import { MS_PER_SECOND } from "@/lib/utils";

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

it("does not replay another user's request", () => {
  failed("steer:another-user");
  expect(screen.queryByRole("button", {name: RETRY})).toBeNull();
});

it.each([
  {message: REQUEST, uploads: [{id: "one", name: "invoice.pdf", media_type: "application/pdf", size_bytes: 20}], ids: []},
  {message: REQUEST, uploads: [], ids: ["one"]},
  {message: "", uploads: [], ids: ["one"]},
])("asks for the original files instead of replaying only the caption for %j", ({message, uploads, ids}) => {
  mockStream([ev({actor: ACTOR, role: "user", text: message, uploads, status: "fleet_error", outcome: OUTCOME.FAILED,
    custom: {requestJson: JSON.stringify({message, uploads: ids})}})]);
  renderThread();
  expect(screen.queryByRole("button", {name: RETRY})).toBeNull();
  expect(screen.getByText(/attach the original files again/i)).toBeTruthy();
  expect(postSteerMock).not.toHaveBeenCalled();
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
