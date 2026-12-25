import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { renderToString } from "react-dom/server";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { sendsOut } from "@/lib/streaming/sends-out";
import { PENDING_SEND_STATE, type PendingSend } from "../delivery/useFleetPendingSends";
import { SendingNotices } from "./SendingNotices";

const SLOW_MS = 5_000;
const send = (operationId: string, text: string, state: PendingSend["state"] = PENDING_SEND_STATE.SENDING): PendingSend =>
  ({operationId, text, state, submittedAtMs: 0});

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  cleanup();
  for (const id of sendsOut.ids()) sendsOut.close(id);
  vi.useRealTimers();
});

it("stays quiet for a quick send, then says a slow one is still on its way", () => {
  sendsOut.open("op-1");
  render(<SendingNotices entries={[send("op-1", "Deploy the canary")]} draftRef={createRef()} />);
  act(() => {vi.advanceTimersByTime(SLOW_MS - 1);});
  expect(screen.queryByRole("status")).toBeNull();
  act(() => {vi.advanceTimersByTime(1);});
  expect(screen.getByRole("status").textContent).toBe("Still sending Deploy the canary");
});

it("names the files of a send that carries no words", () => {
  sendsOut.open("op-1");
  render(<SendingNotices entries={[{...send("op-1", ""), hasFiles: true}]} draftRef={createRef()}
    heldFilesFor={() => [new File(["a"], "q3.pdf"), new File(["b"], "q4.pdf")]} />);
  act(() => {vi.advanceTimersByTime(SLOW_MS);});
  expect(screen.getByRole("status").textContent).toBe("Still sending q3.pdf, q4.pdf");
});

it("cancels its own send, returns to the draft and goes once the send ends", () => {
  const signal = sendsOut.open("op-1");
  const other = sendsOut.open("op-2");
  const draftRef = createRef<HTMLTextAreaElement>();
  render(<><textarea ref={draftRef} /><SendingNotices entries={[send("op-1", "Deploy"), send("op-2", "Stop")]} draftRef={draftRef} /></>);
  act(() => {vi.advanceTimersByTime(SLOW_MS);});
  fireEvent.click(screen.getByRole("button", {name: "Cancel sending Deploy"}));
  expect(signal.aborted).toBe(true);
  expect(other.aborted).toBe(false);
  expect(document.activeElement).toBe(draftRef.current);
  act(() => sendsOut.close("op-1"));
  expect(screen.getAllByRole("status").map(row => row.textContent)).toEqual(["Still sending Stop"]);
});

it("lists neither another tab's send nor one that already failed, and nothing on the server", () => {
  sendsOut.open("op-failed");
  const entries = [send("op-elsewhere", "Another tab"), send("op-failed", "Refused", PENDING_SEND_STATE.REFUSED)];
  render(<SendingNotices entries={entries} draftRef={createRef()} />);
  act(() => {vi.advanceTimersByTime(SLOW_MS);});
  expect(screen.queryByRole("status")).toBeNull();
  expect(renderToString(<SendingNotices entries={[send("op-failed", "Server")]} draftRef={createRef()} />)).toBe("");
});

it("ignores a cancel or an end for a send that is not out", () => {
  const changed = vi.fn();
  const stop = sendsOut.subscribe(changed);
  sendsOut.cancel("op-gone");
  sendsOut.close("op-gone");
  expect(changed).not.toHaveBeenCalled();
  stop();
  sendsOut.open("op-1");
  expect(changed).not.toHaveBeenCalled();
});
