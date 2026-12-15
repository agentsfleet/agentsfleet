import { FLEET_NAME, ev, mockStream, renderThread, threadElement } from "./harness";
import { describe, expect, it } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { OUTCOME, RUNNER_REFUSAL_SENTENCE } from "@/lib/turns/turn-summary";
import { FleetThread } from "@/components/domain/conversation/thread/FleetThread";
import { CONNECTION_STATUS } from "@/components/domain/conversation/stream/useFleetTurnStream";

describe("FleetThread — role rendering: turns and connection", () => {
  it("renders an operator steer and the fleet's reply as separate conversation turns", () => {
    // A durable turn can contain both the trigger and its response. The
    // transcript normalizes those into two assistant-ui message roots so
    // alignment, scrolling, and future actions remain message-scoped.
    mockStream([
      ev({
        role: "user",
        actor: "steer:user_abc",
        text: "please review PR 517",
        reply:
          "Reviewed. Two suggestions, Continuous Integration (CI) passing.",
        status: "processed",
      }),
    ]);
    const { container } = renderThread();
    // The operator's question survives (the old code dropped it for the reply).
    expect(screen.getByText(/please review PR 517/)).toBeTruthy();
    // The fleet's reply survives too without repeating sender chrome.
    expect(screen.getByText(/Reviewed\. Two suggestions/)).toBeTruthy();
    expect(
      screen.getByText("Operator:", { selector: ".sr-only" }),
    ).toBeTruthy();
    expect(
      screen.getByText(`${FLEET_NAME}:`, { selector: ".sr-only" }),
    ).toBeTruthy();
    expect(container.querySelectorAll("[data-message-id]")).toHaveLength(2);
    const replyRow = screen
      .getByText(/Reviewed\. Two suggestions/)
      .closest("[data-role]");
    expect(replyRow?.getAttribute("data-role")).toBe("assistant");
  });

  it("keeps each conversational timestamp outside its message body", () => {
    const sentAt = new Date(Date.UTC(2026, 9, 4, 9, 30, 0));
    mockStream([
      ev({ id: "evt_turn", role: "user", actor: "steer:user_abc", text: "Status?", reply: "All green.", createdAt: sentAt }),
    ]);
    const { container } = renderThread();
    const operator = container.querySelector('[data-role="user"]');
    const reply = container.querySelector('[data-role="assistant"]');
    // Metadata carries the original timestamp separately from message text.
    expect(operator?.querySelector("time")?.getAttribute("datetime")).toBe(sentAt.toISOString());
    expect(reply?.querySelector("time")?.getAttribute("datetime")).toBe(sentAt.toISOString());
  });

  it("announces an API steer with its real sender", () => {
    mockStream([
      ev({
        role: "user",
        actor: "steer:api",
        text: "review from automation",
      }),
    ]);
    renderThread();

    expect(screen.getByText("API:", { selector: ".sr-only" })).toBeTruthy();
    expect(
      screen.queryByText("Operator:", { selector: ".sr-only" }),
    ).toBeNull();
  });

  it("shows the outcome as the fleet's bubble when a turn completes with no reply", () => {
    mockStream([
      ev({
        role: "user",
        actor: "steer:user_abc",
        text: "deploy staging",
        reply: "",
        status: "gate_blocked",
        outcome: OUTCOME.WAITING_APPROVAL,
      }),
    ]);
    renderThread();
    expect(screen.getByText(/deploy staging/)).toBeTruthy();
    // A blocked turn does not render the instruction as if it succeeded — the
    // fleet bubble states the outcome (coding-agent finding #4).
    expect(screen.getByText(OUTCOME.WAITING_APPROVAL)).toBeTruthy();
  });

  it("shows motion but no saved-history band while connecting to an empty thread", async () => {
    mockStream([], { connectionStatus: CONNECTION_STATUS.CONNECTING });
    const { container } = renderThread();
    await screen.findByText("Connecting…");
    expect(
      container.querySelector('[data-connection="connecting"]'),
    ).toBeTruthy();
    expect(container.querySelector('[data-connection="connecting"] .motion-safe\\:animate-pulse')).toBeTruthy();
    expect(screen.queryByTestId("fleet-connection-notice")).toBeNull();
    expect(screen.queryByText(/saved history/i)).toBeNull();
  });

  it("keeps saved history visible while the connection recovers", () => {
    const history = [
      ev({
        role: "assistant",
        actor: "fleet",
        reply: "Saved reply",
      }),
    ];
    mockStream(history, { connectionStatus: CONNECTION_STATUS.CONNECTING });
    const connecting = renderThread();
    expect(screen.queryByTestId("fleet-connection-notice")).toBeNull();
    expect(screen.getByText("Saved reply")).toBeTruthy();
    connecting.unmount();

    mockStream(history, { connectionStatus: CONNECTION_STATUS.RECONNECTING });
    const reconnecting = renderThread();
    expect(screen.getByRole("button", {name: "Reconnecting…"}).getAttribute("aria-disabled")).toBe("true");
    expect(screen.getByText("Saved reply")).toBeTruthy();
    reconnecting.unmount();
  });

  it("keeps recovery in the composer flap when a manual attempt connects", () => {
    mockStream([], { connectionStatus: CONNECTION_STATUS.OFFLINE });
    const view = renderThread();
    expect(screen.getByTestId("fleet-connection-notice")).toBeTruthy();
    expect(screen.getByRole("button", {name: "Reconnect"})).toBeTruthy();
    mockStream([], {connectionStatus: CONNECTION_STATUS.RECONNECTING});
    view.rerender(threadElement());
    expect(screen.getByRole("button", {name: "Reconnecting…"}).getAttribute("aria-disabled")).toBe("true");
    expect(screen.queryByTestId("fleet-chat-header")).toBeNull();
  });

  it("announces arrival once, and only when it was actually waiting", async () => {
    mockStream([], { connectionStatus: CONNECTION_STATUS.CONNECTING });
    const view = renderThread();
    await screen.findByText("Connecting…");
    mockStream([], { connectionStatus: CONNECTION_STATUS.LIVE });
    await act(async () => {
      view.rerender(threadElement());
    });

    const indicator = view.container.querySelector('[data-connection="live"]');
    expect(indicator?.getAttribute("data-arrived")).toBe("true");
    view.unmount();

    // A surface that mounts already-live announces nothing — and now shows
    // nothing either. The header row is chrome for the states that need
    // explaining; arriving to a working stream needs none, so there is no
    // indicator to carry a cue in the first place.
    mockStream([], { connectionStatus: CONNECTION_STATUS.LIVE });
    const fresh = renderThread();
    expect(fresh.container.querySelector('[data-connection="live"]')).toBeNull();
    expect(fresh.container.querySelector('[data-testid="fleet-chat-header"]')).toBeNull();
  });

  it("animates a turn that has started but not spoken yet", () => {
    mockStream([
      ev({
        role: "user",
        actor: "steer:user_abc",
        text: "Howdy",
        reply: "",
        status: "received",
      }),
    ]);
    renderThread();

    const status = screen.getByRole("status", {name: "Working"});
    expect(status.querySelectorAll(".chat-reply-dots > span")).toHaveLength(3);
    expect(screen.queryByText(OUTCOME.WORKING)).toBeNull();
  });

  it("gives queued and running dots stable accessible names", () => {
    const waiting = (clientTimestamp: boolean) =>
      ev({ role: "user", actor: "steer:user_abc", text: "Howdy", reply: "", status: "received", clientTimestamp });
    for (const [queued, name] of [[false, "Working"], [true, "On it"]] as const) {
      mockStream([waiting(queued)]);
      const view = renderThread();
      const status = screen.getByRole("status", {name});
      expect(status.querySelector(".chat-reply-dots")?.getAttribute("aria-hidden")).toBe("true");
      expect(status.textContent).toBe(name);
      view.unmount();
    }
  });

  // The copy affordance is deliberately absent mid-turn: the text it would put
  // on the clipboard is still arriving, and the transcript re-renders per chunk.
  it("offers no copy action while the reply is still streaming", () => {
    mockStream([
      ev({ role: "user", actor: "steer:user_abc", text: "Howdy", reply: "partial ans", status: "received" }),
    ]);
    renderThread();

    expect(screen.queryByRole("button", { name: /copy reply/i })).toBeNull();
    expect(screen.queryByRole("status", { name: "Working" })).toBeNull();
  });

  it("offers a copy action once the reply has settled", () => {
    mockStream([
      ev({ role: "user", actor: "steer:user_abc", text: "Howdy", reply: "The whole answer.", status: "processed" }),
    ]);
    renderThread();

    expect(screen.getByRole("button", { name: /copy reply/i })).toBeTruthy();
    expect(screen.queryByRole("status", { name: "Working" })).toBeNull();
  });

  it("keeps repeated startup failures inline in one expandable activity group", () => {
    const cause = "this host could not build a sandbox for the run";
    mockStream(
      Array.from({ length: 15 }, (_, i) =>
        ev({
          id: `fail_${i}`,
          role: "system",
          actor: "webhook:github",
          text: "edited #541",
          reply: "",
          status: "fleet_error",
          outcome: "Failed a startup safety check",
          failureLabel: "startup_posture",
          failureDetail: cause,
        }),
      ),
    );
    renderThread();

    expect(screen.queryByTestId("fleet-failure-banner")).toBeNull();
    expect(screen.getByTestId("group-count").textContent).toBe("×15");
    expect(
      screen.getByText(RUNNER_REFUSAL_SENTENCE, { exact: false }),
    ).toBeTruthy();
    expect(screen.queryByTestId("failure-guidance")).toBeNull();
    expect(screen.queryByText(cause)).toBeNull();
  });

  it("keeps non-actionable repeated failures compact without guidance", () => {
    mockStream(
      Array.from({ length: 3 }, (_, i) =>
        ev({
          id: `oom_${i}`,
          role: "system",
          actor: "webhook:github",
          text: "edited #541",
          reply: "",
          status: "fleet_error",
          outcome: "Ran out of memory",
          failureLabel: "oom_kill",
          failureDetail: null,
        }),
      ),
    );
    renderThread();

    expect(screen.queryByTestId("fleet-failure-banner")).toBeNull();
    expect(screen.getByTestId("group-count").textContent).toBe("×3");
    expect(screen.getByText("Ran out of memory")).toBeTruthy();
    expect(screen.queryByTestId("failure-guidance")).toBeNull();
  });

  it("animates a still-working integration delivery instead of stating an outcome", () => {
    // A received (streaming) system row has no settled outcome yet, so the
    // compact tick shows motion, not an outcome clause.
    mockStream([
      ev({
        id: "wk",
        role: "system",
        actor: "webhook:github",
        text: "opened #542",
        reply: "",
        status: "received",
        outcome: OUTCOME.WORKING,
      }),
    ]);
    const { container } = renderThread();

    const tick = container.querySelector('[data-compact="true"]');
    expect(tick?.textContent).toContain("opened #542");
    expect(tick?.textContent).not.toContain(OUTCOME.WORKING);
  });

  it("shows no banner for a single failure, and clears it once the fleet recovers", () => {
    const failure = () =>
      ev({
        role: "system",
        actor: "webhook:github",
        text: "edited #541",
        reply: "",
        status: "fleet_error",
        outcome: "Failed a startup safety check",
        failureLabel: "startup_posture",
      });

    mockStream([failure()]);
    const single = renderThread();
    expect(screen.queryByTestId("fleet-failure-banner")).toBeNull();
    single.unmount();

    // Recovery is the case that matters: a banner that outlived it would
    // report a fleet as broken while it is working.
    mockStream([
      failure(),
      failure(),
      ev({
        role: "system",
        actor: "webhook:github",
        text: "edited #542",
        reply: "",
        status: "processed",
      }),
    ]);
    renderThread();
    expect(screen.queryByTestId("fleet-failure-banner")).toBeNull();
  });
});
