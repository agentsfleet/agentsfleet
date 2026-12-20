import { ev, mockStream, renderThread } from "./harness";
import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { OUTCOME, outcomeFor } from "@/lib/turns/turn-summary";

function githubPrEvent(id: string, action: string, number: number, text: string, url?: string) {
  const payloadUrl = url ?? `https://github.com/agentsfleet/agentsfleet/pull/${number}`;
  return ev({
    id,
    role: "system",
    actor: "webhook:github",
    text,
    reply: "",
    status: "processed",
    custom: {
      requestJson: JSON.stringify({
        action,
        repo: "agentsfleet/agentsfleet",
        number,
        url: payloadUrl,
      }),
    },
  });
}

describe("FleetThread — role rendering: links and guidance", () => {
  it("links the repository reference out when the payload carries a URL", () => {
    mockStream([githubPrEvent("link_1", "opened", 541, "opened · agentsfleet/agentsfleet#541")]);
    const { container } = renderThread();

    expect(screen.getByRole("link", { name: "agentsfleet/agentsfleet#541" })).toBeTruthy();
    expect(screen.getByText("opened")).toBeTruthy();
    const link = container.querySelector('a[href^="https://github.com"]');
    expect(link).toBeTruthy();
    expect(link?.getAttribute("rel")).toContain("noopener");
    expect(link?.className).toMatch(/\bmin-h-11\b/);
    expect(link?.className).toMatch(/\bsm:min-h-9\b/);
  });

  it("keeps an activity headline readable when its linked source reference is removed", () => {
    const cases = [
      ["headline_1", "opened", 541, "opened agentsfleet/agentsfleet#541 — Fix routing", "opened · Fix routing"],
      ["headline_2", "edited", 542, "edited · agentsfleet/agentsfleet#542 — Add evidence", "edited · Add evidence"],
      ["headline_3", "closed", 543, "closed agentsfleet/agentsfleet#543 after review", "closed after review"],
      ["headline_4", "synchronized", 544, "synchronized agentsfleet/agentsfleet#544", "synchronized"],
    ] as const;
    mockStream(cases.map(([id, action, num, text]) => githubPrEvent(id, action, num, text)));
    renderThread();

    for (const [, , , , expected] of cases) {
      expect(screen.getByText(expected)).toBeTruthy();
    }
  });

  it("retains an activity headline that does not repeat its linked reference", () => {
    mockStream([githubPrEvent("reference_absent", "opened", 541, "GitHub delivery received")]);
    renderThread();

    expect(screen.getByText("GitHub delivery received")).toBeTruthy();
  });

  it("renders no link for a payload whose URL is not an absolute http(s) address", () => {
    mockStream([
      githubPrEvent("script_url", "opened", 541, "opened · agentsfleet/agentsfleet#541", "javascript:alert(1)"),
    ]);
    const { container } = renderThread();

    expect(screen.getByText("opened · agentsfleet/agentsfleet#541")).toBeTruthy();
    expect(container.querySelector("a[href]")).toBeNull();
  });

  it.each([
    {
      label: "startup failure shows the failing check cause without repeating repair guidance",
      failureLabel: "startup_posture",
      failureDetail: "startup check 'instructions' failed: no instructions configured",
      expectedText: /startup check 'instructions' failed: no instructions configured/,
      forbiddenText: null,
    },
    {
      label: "non-actionable failure class renders no guidance",
      failureLabel: "oom_kill",
      failureDetail: null,
      expectedText: null,
      forbiddenText: "Tell the fleet what to do in its instructions, then retry.",
    },
  ])("failure outcome: $label", ({ failureLabel, failureDetail, expectedText, forbiddenText }) => {
    mockStream([
      ev({
        role: "system",
        actor: "webhook:github",
        text: "edited agentsfleet/agentsfleet#541",
        reply: "",
        status: "fleet_error",
        outcome: outcomeFor({
          status: "fleet_error",
          failure_label: failureLabel,
          failure_detail: failureDetail,
        }),
        failureLabel,
      }),
    ]);
    renderThread();
    if (expectedText) expect(screen.getByText(expectedText)).toBeTruthy();
    if (forbiddenText) expect(screen.queryByText(forbiddenText)).toBeNull();
    expect(screen.queryByTestId("failure-guidance")).toBeNull();
  });

  it("lets the fleet's own reply stand instead of canned guidance", () => {
    mockStream([
      ev({
        role: "system",
        actor: "webhook:github",
        text: "edited agentsfleet/agentsfleet#541",
        reply: "I recovered on the retry and reviewed the change.",
        status: "fleet_error",
        outcome: OUTCOME.FAILED,
        failureLabel: "startup_posture",
      }),
    ]);
    renderThread();
    expect(screen.getByText(/I recovered on the retry/)).toBeTruthy();
    expect(screen.queryByTestId("failure-guidance")).toBeNull();
  });

  it("never leaks the operator account identifier into the transcript", () => {
    const accountId = "user_3gkbgxjnujsxbdxttcwcslpc87k";
    mockStream([
      ev({
        role: "user",
        actor: `steer:${accountId}`,
        text: "morning health check",
      }),
    ]);
    const { container } = renderThread();
    expect(screen.getByText(/morning health check/)).toBeTruthy();
    expect(screen.getByText("Operator").getAttribute("aria-hidden")).toBe("true");
    expect(screen.queryByText("OP")).toBeNull();
    expect(container.textContent).not.toContain(accountId);
  });
});
