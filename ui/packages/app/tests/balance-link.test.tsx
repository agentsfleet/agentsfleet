import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import React from "react";
import { TooltipProvider } from "@agentsfleet/design-system";
import userEvent from "@testing-library/user-event";

vi.mock("next/link", () => ({
  default: ({ href, children, ...rest }: { href: string; children: React.ReactNode }) =>
    React.createElement("a", { href, ...rest }, children),
}));

const {
  BalanceLink,
  ShellBalance,
  formatHeaderBalance,
  BALANCE_HREF,
  BALANCE_LABEL,
  BALANCE_EXHAUSTED_ARIA_LABEL,
} = await import("../components/layout/BalanceLink");

afterEach(() => cleanup());

const link = () => screen.getByRole("link");

describe("BalanceLink", () => {
  it("links to Usage and exposes the exact credit balance on keyboard focus", async () => {
    render(<TooltipProvider><BalanceLink balanceNanos="4806600000" isExhausted={false} /></TooltipProvider>);
    expect(link().getAttribute("href")).toBe(BALANCE_HREF);
    expect(link().getAttribute("aria-label")).toBe(`${BALANCE_LABEL} $4.81`);
    expect(link().textContent).toBe("");
    expect(link().dataset.exhausted).toBeUndefined();
    expect(link().querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    await userEvent.setup().tab();
    expect((await screen.findByRole("tooltip")).textContent).toContain("$4.81");
  });

  it.each([["0", "$0.00"], ["-50000000", "-$0.05"], ["-50", ">-$0.0001"]])(
    "flags an exhausted balance %s with a distinct symbol and accessible text", (balanceNanos, expected) => {
      render(<TooltipProvider><BalanceLink balanceNanos={balanceNanos} isExhausted /></TooltipProvider>);
      expect(link().className).toContain("text-destructive");
      expect(link().dataset.exhausted).toBe("true");
      expect(link().querySelector("svg path")).toBeTruthy();
      expect(link().getAttribute("aria-label")).toBe(`${BALANCE_LABEL} ${expected} · ${BALANCE_EXHAUSTED_ARIA_LABEL}`);
    });
});

describe("formatHeaderBalance", () => {
  it("reads in cents, because $4.8066 is a figure to parse and $4.81 is one to read", () => {
    expect(formatHeaderBalance("4806600000")).toBe("$4.81");
    expect(formatHeaderBalance("17080000000")).toBe("$17.08");
  });

  it("keeps the billing page's precision under a cent, rather than saying $0.00", () => {
    // Rounding a live sub-cent balance to zero would say "spent" where the
    // truth is "nearly" — and the exhausted treatment is what says spent.
    expect(formatHeaderBalance("9400000")).toBe("$0.0094");
    expect(formatHeaderBalance("-9400000")).toBe("-$0.0094");
  });

  it("says so when the balance is smaller than four decimals can show", () => {
    // The same floor the charges table gives a sub-visible debit: below this
    // even the four-decimal formatter returns $0.00, which is the one figure
    // that reads as spent.
    expect(formatHeaderBalance("1")).toBe("<$0.0001");
    expect(formatHeaderBalance("49999")).toBe("<$0.0001");
    expect(formatHeaderBalance("50000")).toBe("$0.0001");
  });

  it("states a true zero as zero", () => {
    expect(formatHeaderBalance("0")).toBe("$0.00");
  });
});

it("shows exhausted credit in the compact Usage menu", () => {
  const at = "2026-12-25T10:00:00Z";
  const billing = {balance_nanos: "0", updated_at: at, is_exhausted: true, exhausted_at: at};
  render(<ShellBalance billing={billing} menu />);
  expect(screen.getByText("$0.00")).toBeTruthy();
  expect(screen.getByText("Credits exhausted").classList.contains("text-destructive")).toBe(true);
});

it("reserves no balance control when billing is unavailable", () => {
  const view = render(<ShellBalance billing={null} />);
  expect(view.container.textContent).toBe("");
  expect(screen.queryByRole("link")).toBeNull();
});
