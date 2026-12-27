import { describe, it, expect } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { renderToString } from "react-dom/server";
import { TooltipProvider } from "./Tooltip";
import { Time, TimeRange } from "./Time";
import { TIME_DEFAULT_LOCALE, formatTimeAbsolute } from "./time-utils";

const ISO = "2026-05-03T10:00:00.000Z";

function renderTime(node: React.ReactElement) {
  return render(<TooltipProvider>{node}</TooltipProvider>);
}

describe("Time", () => {
  it("renders the local creation date across an offset midnight boundary", async () => {
    renderTime(<Time value="2026-11-04T23:30:00-08:00" format="date" />);
    const date = screen.getByText("Nov 5, 2026");
    expect(date).toHaveAttribute("datetime", "2026-11-05T07:30:00.000Z");
    expect(date.tabIndex).toBe(0);
    fireEvent.focus(date);
    expect(await screen.findByRole("tooltip")).toHaveTextContent(formatTimeAbsolute("2026-11-05T07:30:00Z"));
  });
  it("resolves local labels after server rendering and formats report ranges in the browser", () => {
    expect(renderToString(<Time value={ISO} tooltip={false} />)).toContain("—");
    expect(renderToString(<TimeRange from={ISO} through={ISO} />)).toContain("—");
    render(<TimeRange from={ISO} through={ISO} />);
    expect(screen.getByText("May 3, 2026")).toHaveAttribute("datetime", ISO);
  });
  it("renders datetime attr from a string value", () => {
    const { container } = renderTime(<Time value={ISO} tooltip={false} />);
    const t = container.querySelector("time");
    expect(t?.getAttribute("datetime")).toBe(ISO);
  });

  it("renders datetime attr from a Date instance, normalised to ISO", () => {
    const { container } = renderTime(
      <Time value={new Date(ISO)} tooltip={false} />,
    );
    expect(container.querySelector("time")?.getAttribute("datetime")).toBe(ISO);
  });

  it("absolute format uses Intl.DateTimeFormat(en-US) by default", () => {
    const expected = formatTimeAbsolute(ISO, "en-US");
    const { container } = renderTime(
      <Time value={ISO} format="absolute" tooltip={false} />,
    );
    expect(container.querySelector("time")?.textContent).toBe(expected);
  });

  it("formats a named schedule timezone while retaining the canonical instant", () => {
    const {container} = renderTime(<Time value={ISO} timeZone="America/New_York" tooltip={false} />);
    expect(container.querySelector("time")?.textContent).toContain("06:00 AM");
    expect(container.querySelector("time")?.getAttribute("datetime")).toBe(ISO);
    const server = renderToString(<Time value={ISO} timeZone="America/New_York" tooltip={false} />);
    expect(server).toContain("06:00 AM");
  });

  it("keeps an invalid timezone from crashing the surrounding surface", () => {
    const {container} = renderTime(<Time value={ISO} timeZone="unknown/timezone" tooltip={false} />);
    expect(container.querySelector("time")?.textContent).toBe("—");
    expect(container.querySelector("time")?.getAttribute("datetime")).toBe(ISO);
  });

  it("relative format renders 'X ago' for a past value", () => {
    const past = new Date(Date.now() - 5 * 60_000).toISOString();
    const { container } = renderTime(
      <Time value={past} format="relative" tooltip={false} />,
    );
    const txt = container.querySelector("time")?.textContent ?? "";
    expect(txt).toMatch(/\d+ minutes? ago/);
  });

  it("relative format opens a tooltip with the absolute form when none is asked for", async () => {
    const past = new Date(Date.now() - 60 * 60_000).toISOString();
    const { container } = renderTime(<Time value={past} format="relative" />);
    fireEvent.focus(container.querySelector("time") as HTMLElement);
    expect(await screen.findByRole("tooltip")).toHaveTextContent(formatTimeAbsolute(past, TIME_DEFAULT_LOCALE));
  });

  it("datetime format renders the full ISO string as visible text", () => {
    const { container } = renderTime(
      <Time value={ISO} format="datetime" tooltip={false} />,
    );
    expect(container.querySelector("time")?.textContent).toBe(ISO);
  });

  it("renders identical datetime attr in SSR + CSR", () => {
    const node = <Time value={ISO} format="absolute" tooltip={false} />;
    const ssr = renderToString(node);
    const { container } = render(<TooltipProvider>{node}</TooltipProvider>);
    const csrAttr = container.querySelector("time")?.getAttribute("datetime");
    const ssrMatch = ssr.match(/datetime="([^"]+)"/i) ?? ssr.match(/datetime=([^ >]+)/i);
    expect(csrAttr).toBe(ISO);
    expect(ssrMatch?.[1]?.replace(/^"|"$/g, "")).toBe(ISO);
  });

  it("renders without runtime error when tooltipContent overrides the body", () => {
    const past = new Date(Date.now() - 60 * 60_000).toISOString();
    const { container } = renderTime(
      <Time value={past} tooltip tooltipContent="raw-iso-marker" />,
    );
    // Trigger-only by default in jsdom (no hover); the trigger label is the
    // formatted absolute, not the override. Portal-mounted body is asserted
    // separately by Tooltip.test.tsx.
    expect(container.querySelector("time")?.textContent).not.toContain(
      "raw-iso-marker",
    );
  });

  it("renders a soft-fail fallback for an Invalid Date input (no throw)", () => {
    // Pre-migration: `new Date("nope").toLocaleString()` returned "Invalid Date"
    // without throwing. <Time> must preserve that contract — otherwise a junk
    // value crashes the surrounding subtree (server components → 500).
    expect(() => {
      const { container } = renderTime(<Time value="not-a-date" tooltip={false} />);
      const t = container.querySelector("time");
      expect(t).not.toBeNull();
      expect(t?.getAttribute("datetime")).toBeNull();
      expect(t?.textContent).toBe("—");
    }).not.toThrow();
  });

  it("uses labelOverride as the fallback text when value is invalid", () => {
    const { container } = renderTime(
      <Time value="bogus" label="n/a" tooltip={false} />,
    );
    expect(container.querySelector("time")?.textContent).toBe("n/a");
  });

  it("clock format renders time-of-day only and tolerates hydration re-resolution", () => {
    // The clock label depends on the renderer's timezone (a UTC server and a
    // local browser disagree), mirroring the relative format's dependence on
    // Date.now() — both must survive the label re-resolving client-side.
    const { container } = renderTime(
      <Time value="2026-07-21T10:42:17.000Z" format="clock" tooltip={false} />,
    );
    const el = container.querySelector("time");
    expect(el?.getAttribute("datetime")).toBe("2026-07-21T10:42:17.000Z");
    expect(el?.textContent).toMatch(/\d{1,2}:\d{2}:\d{2}/);
    expect(el?.textContent).not.toMatch(/2026/);
  });
});
