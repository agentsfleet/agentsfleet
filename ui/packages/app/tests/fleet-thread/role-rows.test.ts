import { FLEET_NAME, WS, ZID, ev, mockStream, renderThread } from "./harness";
import React from "react";
import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { FleetThread } from "@/components/domain/conversation/thread/FleetThread";
import { RUNNER_REFUSAL_SENTENCE } from "@/lib/turns/turn-summary";

describe("FleetThread — role rendering: row kinds and badges", () => {
  it("identifies the sending fleet on an incoming handoff", () => {
    const senderId = "0199a801-1000-7000-8000-0000000000c0";
    mockStream([
      ev({
        role: "user",
        actor: `fleet:${senderId}`,
        text: `[from fleet bob, fleet_id ${senderId}; use fleet_steer to that id for answers or follow-ups only, skip acknowledgments]\nThe check passed.`,
      }),
    ]);
    renderThread();
    expect(screen.getByText("@bob")).toBeTruthy();
    expect(screen.getByText("The check passed.")).toBeTruthy();
  });

  it("aligns the fleet name and Guffy above a reply", () => {
    mockStream([ev({ role: "assistant", actor: "fleet", reply: "reviewed it" })]);
    renderThread();
    expect(screen.getByTestId("fleet-message-sender").textContent).toBe(FLEET_NAME);
    expect(screen.getByTestId("fleet-message-sender").querySelector('[data-slot="guffy-avatar"]')).toBeTruthy();
    expect(screen.getByText("reviewed it")).toBeTruthy();
  });

  it("uses Fleet as the accessible sender when its name is unavailable", () => {
    mockStream([ev({ role: "assistant", actor: "fleet", reply: "reviewed it" })]);
    render(
      React.createElement(FleetThread, {
        workspaceId: WS,
        fleetId: ZID,
        senderLabel: "",
        initial: [],
        viewer: null,
        senderNames: [],
      }),
    );
    expect(screen.getByTestId("fleet-message-sender").textContent).toBe("Fleet");
    expect(screen.getByText("reviewed it")).toBeTruthy();
  });

  it("keeps conversation metadata compact and retains the recorded timestamp", () => {
    mockStream([ev({ role: "assistant", actor: "fleet", text: "reviewed it" })]);
    const { container } = renderThread();
    expect(container.querySelector("[data-chip]")).toBeNull();
    expect(container.querySelector("time")?.hasAttribute("datetime")).toBe(true);
  });

  it.each([
    ["cron", "tick · */30 * * * * · 09:30 UTC", "Woke up on schedule", /tick/],
    ["continuation", "resumed after gate", "Continuation", /resumed after gate/],
    ["gate_blocked", "blocked on approval", "Approval gate", /blocked on approval/],
  ] as const)("renders %s system row with label %j", (actor, text, label, bodyMatch) => {
    mockStream([ev({ role: "system", actor, text })]);
    renderThread();
    expect(screen.getByText(label)).toBeTruthy();
    expect(screen.getByText(bodyMatch)).toBeTruthy();
  });

  it.each([
    [
      "github-app",
      "opened · owner/repo#7",
      '{"repo":"owner/repo"}',
      /"repo":\s*"owner\/repo"/,
    ],
    [
      "webhook:github",
      "workflow_run · main · success",
      '{"action":"completed"}',
      /"action":\s*"completed"/,
    ],
  ] as const)(
    "offers collapsible payload disclosure for %s",
    (actor, text, requestJson, payloadMatch) => {
      mockStream([ev({ role: "system", actor, text, custom: { requestJson } })]);
      renderThread();
      expect(screen.getByText("GitHub App")).toBeTruthy();
      expect(screen.getByText(text)).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Recorded event data" }));
      expect(screen.getByText(payloadMatch)).toBeTruthy();
    },
  );

  it("uses the canonical outcome when a webhook has no response text", () => {
    mockStream([
      ev({
        role: "system",
        actor: "webhook:github",
        text: "",
        status: "fleet_error",
        outcome: "Failed a startup safety check",
        failureLabel: "startup_posture",
        custom: { requestJson: "{}" },
      }),
    ]);
    renderThread();
    expect(screen.getByText("GitHub App")).toBeTruthy();
    expect(screen.getByText(RUNNER_REFUSAL_SENTENCE)).toBeTruthy();
  });
});
