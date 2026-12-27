import React from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { SteerComposer } from "./SteerComposer";
import { PENDING_SEND_STATE, type PendingSend } from "../delivery/useFleetPendingSends";

const { composer, aui } = vi.hoisted(() => {
  const state: {text: string; isEmpty: boolean; quote?: {text: string}; attachments: Array<{type: string}>} =
    { text: "", isEmpty: true, attachments: [] };
  const setText = vi.fn((text: string) => {
    state.text = text;
    state.isEmpty = text.length === 0;
  });
  const setQuote = vi.fn((quote: {text: string} | undefined) => {state.quote = quote;});
  // One client for every render, as the runtime's is: an effect keyed on it
  // must not re-run merely because the component rendered.
  return {
    composer: { state, setText, setQuote },
    aui: { composer: () => ({ getState: () => state, setText, setQuote }) },
  };
});

const FLEET_PATH = "/w/ws_1/fleets/fleet_1";
vi.mock("next/navigation", () => ({ usePathname: () => FLEET_PATH }));
const setup = vi.hoisted(() => ({ modelChanging: false }));
// The picker reads the same choice; with no model change on its way there is no choice to read.
vi.mock("../../models/FleetModelContext", () => ({ useFleetModelChoice: () => setup.modelChanging
  ? { models: [], selected: null, label: "Saved model", changing: true, error: null, select: () => {} } : null }));

vi.mock("@assistant-ui/react", () => ({
  ComposerPrimitive: {
    Root: ({ children, ...rest }: { children: React.ReactNode }) => <div {...rest}>{children}</div>,
    Input: ({ children, placeholder, submitMode }: { children: React.ReactElement; placeholder?: string; submitMode?: string }) =>
      React.cloneElement(children, { placeholder, "data-submit-mode": submitMode } as Record<string, unknown>),
    Send: ({ children }: { children: React.ReactElement }) => children,
    Attachments: () => null,
    Quote: () => null,
    QuoteText: () => null,
    QuoteDismiss: () => null,
  },
  useAui: () => aui,
  useAuiEvent: () => {},
  useAuiState: <T,>(selector: (s: { composer: typeof composer.state; thread: {capabilities: {attachments: boolean}} }) => T) =>
    selector({ composer: composer.state, thread: {capabilities: {attachments: false}} }),
}));

import {
  DISMISS_LABEL as DISMISS,
  RESEND_LABEL as RESEND,
  SEND_LABEL as SEND,
  SEND_AS_NEW_LABEL as SEND_AS_NEW,
  SEND_CONFLICT_TEXT as SEND_CONFLICT,
  SEND_FAILED_TEXT as SEND_FAILED,
  SEND_UNCONFIRMED_TEXT as SEND_UNCONFIRMED,
} from "@/tests/fleet-thread/steer-copy";
import type { TurnStop } from "./useTurnStop";

const SUBMITTED_AT_MS = 1_700_000_000_000;

function entry(over: Partial<PendingSend> & { operationId: string }): PendingSend {
  return { text: "deploy the canary", state: PENDING_SEND_STATE.REFUSED, submittedAtMs: SUBMITTED_AT_MS, ...over };
}

const REFUSED = entry({ operationId: "op-refused" });
const noop = () => {};

type Handlers = { onResend?: (id: string) => void; onDismiss?: (id: string) => void; onRestored?: (id: string, text: string) => void; turnStop?: TurnStop };

function view(pending: PendingSend[], handlers: Handlers & {heldFilesFor?: (id: string) => readonly File[] | undefined} = {}) {
  return (
    <SteerComposer
      pending={pending}
      onResend={handlers.onResend ?? noop}
      heldFilesFor={handlers.heldFilesFor}
      onDismiss={handlers.onDismiss ?? noop}
      onRestored={handlers.onRestored ?? noop}
      onDraft={noop}
      turnStop={handlers.turnStop}
    />
  );
}

function draft(text: string) {
  composer.state.text = text;
  composer.state.isEmpty = text.length === 0;
}

afterEach(() => {
  cleanup();
  setup.modelChanging = false;
  composer.state.attachments = [];
  draft("");
  composer.setText.mockClear();
  composer.setQuote(undefined);
  composer.setQuote.mockClear();
});

describe("SteerComposer", () => {
  it("shows an image refusal without restoring or resending the text alone after a reload", () => {
    const image = entry({operationId: "image", hasFiles: true, errorDetail: "Model Text-only cannot receive images"});
    render(view([image], {heldFilesFor: () => undefined}));
    expect(screen.getByText("Model Text-only cannot receive images")).toBeTruthy();
    expect(screen.getByText(/Files are unavailable in this tab. Attach the original files again/)).toBeTruthy();
    expect(screen.queryByRole("button", {name: RESEND})).toBeNull();
    expect(composer.setText).not.toHaveBeenCalled();
  });

  it("keeps retry available without restoring plain text when a pending send carries saved uploadIds", () => {
    const saved = entry({operationId: "saved-upload", text: "Check brief", uploadIds: ["0190a3b4-0000-7000-8000-000000000010"]});
    render(view([saved], {heldFilesFor: () => undefined}));
    expect(screen.queryByText(/Files are unavailable/)).toBeNull();
    expect(screen.getByRole("button", {name: RESEND})).toBeTruthy();
    expect(composer.setText).not.toHaveBeenCalled();
  });
  it("names each file-only retry and keeps the scrollable notices keyboard accessible", () => {
    const pending = ["alpha", "beta"].map(operationId => entry({operationId, hasFiles: true, text: ""}));
    render(view(pending, {heldFilesFor: id => [new File([], `${id}.pdf`)]}));
    const list = screen.getByRole("list", {name: "Unsent messages"});
    list.focus();
    expect(document.activeElement).toBe(list);
    const retries = screen.getAllByRole("button", {name: RESEND});
    expect(retries.map(button => document.getElementById(button.getAttribute("aria-describedby") ?? "")?.textContent))
      .toEqual(["alpha.pdf", "beta.pdf"]);
  });

  it("renders an enabled composer that submits on Enter", () => {
    render(view([]));
    const textarea = screen.getByRole("textbox") as HTMLTextAreaElement;
    expect(textarea.disabled).toBe(false);
    expect(textarea.dataset.submitMode).toBe("enter");
    expect(screen.getByRole("button", { name: "Send" })).toBeTruthy();
    expect(composer.setText).not.toHaveBeenCalled();
  });

  it("exposes no pending hold — a submitted message is sent, never parked", () => {
    // The browser-side queue is gone: ordering belongs to the fleet's own
    // event stream, and a held message was indistinguishable from a lost one.
    render(view([entry({ operationId: "op-flight", state: PENDING_SEND_STATE.SENDING })]));
    expect(screen.queryByText(/queued/i)).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
    // A send still in flight is the optimistic row's to show, not the notice's.
    expect(screen.queryByRole("alert")).toBeNull();
    expect(composer.setText).not.toHaveBeenCalled();
  });

  it("puts the newest unresolved text back into a composer that mounts empty, and lists every send with Resend", () => {
    const pending = [entry({ operationId: "op-a", text: "first refused" }), entry({ operationId: "op-b", text: "second refused" })];
    const onRestored = vi.fn();
    const viewed = render(view(pending, { onRestored }));
    expect(composer.setText).toHaveBeenCalledExactlyOnceWith("second refused");
    // The delivery layer is told which send the draft is, so an unchanged Send
    // of it reuses that send's id.
    expect(onRestored).toHaveBeenCalledExactlyOnceWith("op-b", "second refused");
    // The runtime re-renders subscribers on a text change; the mock does not.
    viewed.rerender(view(pending));
    expect(screen.getAllByText(SEND_FAILED)).toHaveLength(2);
    expect(screen.getByText("first refused")).toBeTruthy();
    expect(screen.getByText("second refused")).toBeTruthy();
    const resends = screen.getAllByRole("button", { name: RESEND });
    expect(resends).toHaveLength(2);
    // Resend posts the ledger record itself; it is not the composer's submit.
    for (const button of resends) expect(button.getAttribute("type")).toBe("button");
  });

  it("leaves a refusal while mounted to assistant-ui, and never overwrites a draft", () => {
    // Mounted clean: a refusal arriving later is returned by the runtime's
    // MessageNotSentError handling, not by this component.
    const viewed = render(view([]));
    viewed.rerender(view([REFUSED]));
    expect(composer.setText).not.toHaveBeenCalled();
    expect(screen.getByText(SEND_FAILED)).toBeTruthy();
    expect(screen.getByRole("button", { name: RESEND })).toBeTruthy();
    cleanup();
    // Mounted over a draft: the draft stays. Resend still works — it sends
    // the ledger record, not the draft.
    draft("and roll back staging");
    render(view([REFUSED]));
    expect(composer.setText).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: RESEND })).toBeTruthy();
  });

  it("preserves a newly staged attachment when retrying an older text send", () => {
    draft(REFUSED.text);
    composer.state.attachments = [{type: "file"}];
    const onResend = vi.fn();
    render(view([REFUSED], {onResend}));
    fireEvent.click(screen.getByRole("button", {name: RESEND}));
    expect(onResend).toHaveBeenCalledWith(REFUSED.operationId);
    expect(composer.setText).not.toHaveBeenCalled();
  });

  it("test_resend_posts_ledger_record_once", () => {
    const onResend = vi.fn();
    draft(REFUSED.text);
    render(view([REFUSED], { onResend }));
    fireEvent.click(screen.getByRole("button", { name: RESEND }));
    expect(onResend).toHaveBeenCalledExactlyOnceWith("op-refused");
    // The draft WAS the refused text, so it is cleared: Enter must not send
    // the same words again under a second id.
    expect(composer.setText).toHaveBeenLastCalledWith("");
    composer.setText.mockClear();

    // A draft that moved on is the operator's; Resend leaves it alone.
    draft("something else");
    fireEvent.click(screen.getByRole("button", { name: RESEND }));
    expect(onResend).toHaveBeenCalledTimes(2);
    expect(composer.setText).not.toHaveBeenCalledWith("");
  });

  it("test_unknown_delivery_notice", () => {
    render(view([entry({ operationId: "op-lost", state: PENDING_SEND_STATE.UNKNOWN })]));
    expect(screen.getByText(SEND_UNCONFIRMED)).toBeTruthy();
    expect(screen.queryByText(SEND_FAILED)).toBeNull();
    expect(screen.getByRole("button", { name: RESEND })).toBeTruthy();
    expect(screen.getByRole("alert")).toBeTruthy();
  });

  it.each([
    [PENDING_SEND_STATE.TARGET_MISSING, "Fleet @missing-audit-recipient was not found in this workspace. Check the name or choose a fleet with @, then send again."],
    [PENDING_SEND_STATE.TARGET_INACTIVE, "Fleet @missing-audit-recipient is not active. Choose an active fleet with @, then send again."],
  ] as const)("keeps the addressed draft and actionable guidance for %s", (state, guidance) => {
    const text = "@missing-audit-recipient Check status";
    render(view([entry({operationId: "target-refusal", text, state})]));
    expect(screen.getByText(guidance)).toBeTruthy();
    expect(composer.setText).toHaveBeenCalledExactlyOnceWith(text);
    expect(screen.getByRole("button", {name: RESEND})).toBeTruthy();
    expect(screen.queryByText(SEND_FAILED)).toBeNull();
    expect(screen.queryByText(SEND_UNCONFIRMED)).toBeNull();
  });

  it("names the current fleet for an unaddressed refusal", () => {
    render(view([entry({operationId: "unaddressed", text: "Try the build", state: PENDING_SEND_STATE.TARGET_INACTIVE})]));
    expect(screen.getByText(/^This fleet is not active/)).toBeTruthy();
  });

  it("does not call a recipient missing when its lookup or send was unconfirmed", () => {
    render(view([entry({operationId: "target-unconfirmed", text: "@missing-audit-recipient Check status", state: PENDING_SEND_STATE.UNKNOWN})]));
    expect(screen.getByText(SEND_UNCONFIRMED)).toBeTruthy();
    expect(screen.queryByText(/was not found in this workspace|is not active/)).toBeNull();
  });

  it("test_sign_in_returns_to_the_fleet: an expired session signs in back to this fleet, restores the text, and offers Resend", () => {
    render(view([entry({ operationId: "op-session", state: PENDING_SEND_STATE.SESSION })]));
    expect(screen.getByRole("link", { name: "Sign in" }).getAttribute("href")).toBe(`/sign-in?redirect_url=${encodeURIComponent(FLEET_PATH)}`);
    expect(screen.getByRole("button", { name: RESEND })).toBeTruthy();
    expect(composer.setText).toHaveBeenCalledExactlyOnceWith("deploy the canary");
  });

  it("creates a fleet from the first message with its own placeholder, label and inline mention", () => {
    render(<SteerComposer creating pending={[]} onResend={noop} onDismiss={noop} onRestored={noop} onDraft={noop} />);
    expect(screen.getByRole("textbox").getAttribute("placeholder")).toBe("What would you like your fleet to do?");
    expect(screen.getByLabelText("New fleet composer")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Mention a fleet" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Address a workspace fleet" })).toBeNull();
    expect(screen.queryByRole("button", { name: /upload|attach|insert/i })).toBeNull();
    expect(screen.getByRole("button", { name: SEND })).toBeTruthy();
  });

  it("holds Send while the fleet's model is changing", () => {
    setup.modelChanging = true;
    draft("roll back");
    render(view([]));
    expect((screen.getByRole("button", { name: SEND }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("leaves a long draft's length to the daemon: no counter, no hint, and Send stays enabled", () => {
    // 65,536 three-byte characters: 192 KiB of draft.
    draft("€".repeat(65_536));
    render(view([]));
    expect(screen.queryByText(/ bytes$/)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect((screen.getByRole("button", { name: SEND }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("restores once per ledger, so the signed-in user's own ledger is restored when it arrives", () => {
    // Before the user is known the ledger is memory-only and empty.
    const signedOut = vi.fn();
    const viewed = render(view([], { onRestored: signedOut }));
    expect(composer.setText).not.toHaveBeenCalled();
    const signedIn = vi.fn();
    viewed.rerender(view([REFUSED], { onRestored: signedIn }));
    expect(composer.setText).toHaveBeenCalledExactlyOnceWith(REFUSED.text);
    expect(signedIn).toHaveBeenCalledExactlyOnceWith("op-refused", REFUSED.text);
    // A later refusal on the same ledger is assistant-ui's to return, not this.
    draft("");
    viewed.rerender(view([REFUSED, entry({ operationId: "op-later", text: "later" })], { onRestored: signedIn }));
    expect(composer.setText).toHaveBeenCalledTimes(1);
    expect(signedOut).not.toHaveBeenCalled();
  });

  it("returns focus to the draft after Resend or Dismiss, and names the message Resend acts on", () => {
    draft("typing on");
    render(view([REFUSED]));
    const resend = screen.getByRole("button", { name: RESEND });
    const described = document.getElementById(resend.getAttribute("aria-describedby") ?? "");
    expect(described?.textContent).toBe(REFUSED.text);
    fireEvent.click(resend);
    expect(document.activeElement).toBe(screen.getByRole("textbox"));
    resend.focus();
    fireEvent.click(screen.getByRole("button", { name: DISMISS }));
    expect(document.activeElement).toBe(screen.getByRole("textbox"));
  });

  it("offers a conflict no Resend, only Dismiss or Send as new", () => {
    const onResend = vi.fn();
    render(view([entry({ operationId: "op-spent", state: PENDING_SEND_STATE.CONFLICT })], { onResend }));
    expect(screen.getByText(SEND_CONFLICT)).toBeTruthy();
    expect(screen.queryByRole("button", { name: RESEND })).toBeNull();
    expect(screen.getByRole("button", { name: DISMISS })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: SEND_AS_NEW }));
    expect(onResend).toHaveBeenCalledExactlyOnceWith("op-spent");
  });

  it("shows nothing for a dismissed send, and never restores its text", () => {
    render(view([entry({ operationId: "op-gone", text: "", state: PENDING_SEND_STATE.DISMISSED })]));
    expect(screen.queryByRole("list")).toBeNull();
    expect(composer.setText).not.toHaveBeenCalled();
  });

  it("test_dismiss_removes_one_entry", () => {
    const onDismiss = vi.fn();
    render(view([entry({ operationId: "op-a", text: "a" }), entry({ operationId: "op-b", text: "b" })], { onDismiss }));
    const [first] = screen.getAllByRole("button", { name: DISMISS });
    fireEvent.click(first as HTMLElement);
    expect(onDismiss).toHaveBeenCalledExactlyOnceWith("op-a");
  });

  it("announces an unconfirmed stop alongside the available Stop control", () => {
    render(view([], {turnStop: {visible: true, stopping: false, stop: noop, notice: "Couldn’t confirm that the turn stopped. Try Stop again."}}));
    expect(screen.getByRole("alert").textContent).toContain("Try Stop again");
    expect(screen.getByRole("button", {name: "Stop"})).toHaveProperty("disabled", false);
  });

  it("replaces an empty Send with Stop while a turn runs and allows a drafted follow-up", () => {
    const stop = vi.fn();
    const viewed = render(view([], { turnStop: { visible: false, stopping: false, stop } }));
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
    viewed.rerender(view([], { turnStop: { visible: true, stopping: false, stop } }));
    const button = screen.getByRole("button", { name: "Stop" });
    // Not the composer's submit: a press must never send the draft.
    expect(button.getAttribute("type")).toBe("button");
    expect(screen.queryByRole("button", { name: SEND })).toBeNull();
    fireEvent.click(button);
    expect(stop).toHaveBeenCalledOnce();
    viewed.rerender(view([], { turnStop: { visible: true, stopping: true, stop } }));
    expect(screen.getByRole("button", { name: "Stop" })).toHaveProperty("disabled", true);
    composer.setText("Try the smaller change");
    viewed.rerender(view([], { turnStop: { visible: true, stopping: true, stop } }));
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
    const send = screen.getByRole("button", { name: SEND });
    send.focus();
    viewed.rerender(view([], { turnStop: { visible: false, stopping: false, stop } }));
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
    expect(screen.getByRole("button", { name: SEND })).toBe(send);
    expect(document.activeElement).toBe(send);
  });
});
