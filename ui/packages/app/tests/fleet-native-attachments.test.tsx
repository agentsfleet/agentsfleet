import {ACCEPTED, composerInput, send} from "./fleet-thread/steer-helpers";
import {WS, ZID, SUBJECT, FLEET_NAME, appendMessage, threadElement, mockStream, renderThread, postSteerMock} from "./fleet-thread/harness";
import {act, fireEvent, render, renderHook, screen, waitFor} from "@testing-library/react";
import {expect, it, vi} from "vitest";
import {MessageNotSentError} from "@assistant-ui/react";
import {ERROR_CODE} from "@/lib/errors";
import {useMessageDelivery} from "@/components/domain/conversation/delivery/useFleetMessageDelivery";
import {PENDING_SEND_STATE, useFleetPendingSends} from "@/components/domain/conversation/delivery/useFleetPendingSends";

async function choose(...files: File[]) {
  fireEvent.click(screen.getByRole("button", {name: "Attach files"}));
  const input = document.querySelector<HTMLInputElement>('input[type="file"]');
  if (!input) throw new Error("The native attachment picker must mount its file input");
  await act(async () => {fireEvent.change(input, {target: {files}});});
}

it("sends a file of any size and shows the daemon's own refusal beside the message", async () => {
  mockStream([]);
  postSteerMock.mockResolvedValueOnce({ok: false, status: 413, error: "Uploaded file exceeds the 20 MiB limit", errorCode: "UZ-REQ-002"});
  renderThread();
  const large = new File(["sample"], "too-large.txt");
  Object.defineProperty(large, "size", {value: 21 * 1024 * 1024});
  await choose(large, new File(["yes"], "ok.txt"));
  expect(screen.queryByRole("alert")).toBeNull();
  await send("Review both");
  expect(postSteerMock.mock.calls[0]?.[5]).toMatchObject([{name: "too-large.txt"}, {name: "ok.txt"}]);
  const notice = await screen.findByRole("list", {name: "Unsent messages"});
  expect(notice.textContent).toContain("Uploaded file exceeds the 20 MiB limit");
  expect(notice.textContent).toContain("too-large.txt, ok.txt");
  expect(composerInput().value).toBe("Review both");
});

it("sends extensionless files without a MIME type through the standard all-files picker", async () => {
  mockStream([]);
  postSteerMock.mockResolvedValueOnce(ACCEPTED("turn_readme"));
  renderThread();
  const readme = new File(["notes"], "README");
  const notes = new File(["other"], "資料");
  await choose(readme, notes);
  await send("Compare these");
  const files = postSteerMock.mock.calls[0]?.[5];
  expect(files).toHaveLength(2);
  expect(files?.[0]).toBe(readme);
  expect(files?.[1]).toBe(notes);
  expect(screen.queryByTitle("README")).toBeNull();
});

it("removes a chosen file before it is sent", async () => {
  mockStream([]); renderThread();
  await choose(new File(["sample"], "README"));
  expect(screen.getByTitle("README")).toBeTruthy();
  expect(screen.queryByText("6 B")).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: "Remove attachment"}));
  await waitFor(() => expect(screen.queryByText("README")).toBeNull());
});

it("returns a rejected file with the draft and clears both on a matching retry", async () => {
  mockStream([]);
  postSteerMock.mockResolvedValueOnce({ok: false, status: 400, error: "Cannot save report"})
    .mockResolvedValueOnce(ACCEPTED("turn_report"));
  renderThread();
  const file = new File(["bytes"], "report.bin");
  await choose(file);
  await send("Please review");
  expect(await screen.findByText("Cannot save report")).toBeTruthy();
  expect((await screen.findByTitle(file.name)).textContent).toBe(file.name);
  expect(composerInput().value).toBe("Please review");
  await act(async () => {fireEvent.click(screen.getByRole("button", {name: "Try again"}));});
  await waitFor(() => expect(postSteerMock).toHaveBeenCalledTimes(2));
  expect(postSteerMock.mock.calls[1]?.[5]?.[0]).toBe(file);
  expect(composerInput().value).toBe("");
  expect(screen.queryByTitle(file.name)).toBeNull();
});

it("names the failed upload and preserves the original draft while editing", async () => {
  mockStream([]);
  postSteerMock.mockResolvedValueOnce({ok: false, status: 503, error: "Storage unavailable", errorCode: ERROR_CODE.UPLOAD_STORAGE_UNAVAILABLE});
  renderThread();
  await choose(new File(["notes"], "release-notes.txt"));
  await send("Review the notes");
  const notice = await screen.findByRole("list", {name: "Unsent messages"});
  expect(notice.textContent).toContain("Couldn’t upload release-notes.txt.");
  expect(notice.textContent).toContain("Your draft is saved in this tab.");
  expect(composerInput().value).toBe("Review the notes");
  fireEvent.change(composerInput(), {target: {value: "A new question"}});
  await waitFor(() => expect(notice.textContent).toContain("Review the notes"));
  expect(screen.getByRole("button", {name: "Try again"})).toBeTruthy();
});

it("keeps the Summary toggle in the workspace header with the thread mounted", () => {
  mockStream([]);
  const {container} = render(<div data-fleet-workspace><header data-summary-slot />{threadElement()}</div>);
  expect(container.querySelector("[data-summary-slot] button")?.textContent).toBe("Summary");
});

function delivery() {
  const scope = {workspaceId: WS, fleetId: ZID, subject: SUBJECT};
  const stream = {appendOptimistic: vi.fn(() => "pending"), reconcileOptimistic: vi.fn(), discardOptimistic: vi.fn()};
  return renderHook(() => {
    const {writers} = useFleetPendingSends(scope);
    const actions = useMessageDelivery({...scope, ...stream, fleetName: FLEET_NAME, writers});
    return {writers, actions};
  });
}

it("retries the same operation and releases its local file after acceptance", async () => {
  postSteerMock.mockResolvedValueOnce({ok: false, status: 400, error: "Files unavailable"}).mockResolvedValueOnce(ACCEPTED("saved"));
  const {result} = delivery();
  const file = new File(["png"], "picture.png");
  await act(async () => {
    await expect(result.current.actions.onNew({...appendMessage("deploy"), attachments: [{
      id: "picture", type: "file", file, name: file.name, status: {type: "complete"}, content: [],
    }]})).rejects.toBeInstanceOf(MessageNotSentError);
  });
  const operation = postSteerMock.mock.calls[0]?.[3];
  expect(result.current.actions.heldFilesFor(operation)?.[0]).toBe(file);
  expect(result.current.writers.find(operation)).toMatchObject({state: PENDING_SEND_STATE.REFUSED, errorDetail: "Files unavailable"});
  await act(async () => {result.current.actions.resend(operation);});
  expect(postSteerMock.mock.calls[1]?.[3]).toBe(operation);
  expect(postSteerMock.mock.calls[1]?.[5]?.[0]).toBe(file);
  expect(result.current.actions.heldFilesFor(operation)).toBeUndefined();
});

it("blocks a text retry after a remount loses the original file", async () => {
  const first = delivery();
  const operation = "previous-send";
  await act(async () => {
    first.result.current.writers.begin({operationId: operation, text: "deploy", hasFiles: true, submittedAtMs: Date.now()});
    first.result.current.writers.fail(operation, PENDING_SEND_STATE.UNKNOWN);
  });
  first.unmount();
  const {result} = delivery();
  expect(result.current.writers.find(operation)?.hasFiles).toBe(true);
  expect(result.current.actions.heldFilesFor(operation)).toBeUndefined();
  act(() => {result.current.actions.resend(operation);});
  expect(postSteerMock).not.toHaveBeenCalled();
  act(() => {result.current.actions.dismiss(operation);});
  expect(result.current.writers.find(operation)).toBeUndefined();
});

it.each(["", "deploy"])("preserves other file conflicts with caption %j and releases the original handles on retry", async text => {
  const conflict = {ok: false, status: 409, error: "Already used", errorCode: ERROR_CODE.AGENTSFLEET_OPERATION_CONFLICT};
  postSteerMock.mockResolvedValueOnce(conflict).mockResolvedValueOnce(conflict)
    .mockResolvedValueOnce({ok: false, status: 503, error: "Retry"}).mockResolvedValueOnce(ACCEPTED("saved"));
  const {result} = delivery();
  const first = new File(["A"], "same.txt");
  const next = new File(["B"], "same.txt");
  for (const file of [first, next, next]) {
    await act(async () => {
      await expect(result.current.actions.onNew({...appendMessage(text), attachments: [{
        id: "file", type: "file", file, name: file.name, status: {type: "complete"}, content: [],
      }]})).rejects.toBeInstanceOf(MessageNotSentError);
    });
  }
  const [a, b, c] = postSteerMock.mock.calls.map(call => call[3]);
  expect(new Set([a, b, c]).size).toBe(3);
  expect(result.current.writers.find(a)?.state).toBe(PENDING_SEND_STATE.CONFLICT);
  expect(result.current.writers.find(b)).toBeUndefined();
  expect(result.current.actions.heldFilesFor(a)?.[0]).toBe(first);
  expect(result.current.actions.heldFilesFor(b)).toBeUndefined();
  expect(result.current.actions.heldFilesFor(c)?.[0]).toBe(next);
  await act(async () => {result.current.actions.resend(a);});
  expect(postSteerMock.mock.calls[3]?.[5]?.[0]).toBe(first);
  expect(result.current.actions.heldFilesFor(a)).toBeUndefined();
  expect(result.current.actions.heldFilesFor(c)?.[0]).toBe(next);
});

it.each([false, true])("reuses a dismissed unconfirmed upload only for the original file (replacement %s)", async replace => {
  postSteerMock.mockResolvedValueOnce({ok: false, status: 503, error: "Unavailable"}).mockResolvedValueOnce(ACCEPTED("saved"));
  const {result} = delivery();
  const original = new File(["A"], "notes.txt");
  const submit = (file: File) => result.current.actions.onNew({...appendMessage("deploy"), attachments: [{
    id: "file", type: "file", file, name: file.name, status: {type: "complete"}, content: [],
  }]});
  await act(async () => {await expect(submit(original)).rejects.toBeInstanceOf(MessageNotSentError);});
  const operation = postSteerMock.mock.calls[0]?.[3];
  act(() => result.current.actions.dismiss(operation));
  expect(result.current.actions.heldFilesFor(operation)).toBeUndefined();
  const retry = replace ? new File(["B"], original.name) : original;
  await act(async () => {await submit(retry);});
  expect(postSteerMock.mock.calls[1]?.[5]?.[0]).toBe(retry);
  expect(postSteerMock.mock.calls[1]?.[3] === operation).toBe(!replace);
});
