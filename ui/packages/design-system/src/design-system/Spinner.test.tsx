import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";

import { PixelGuffy } from "./PixelGuffy";
import { Spinner } from "./Spinner";

describe("Spinner", () => {
  it("is a polite status region marked busy", () => {
    const { getByRole } = render(<Spinner />);
    const el = getByRole("status");
    expect(el.getAttribute("aria-busy")).toBe("true");
  });

  it("uses a decorative brand signal without nesting another live status", () => {
    const { getByRole, queryAllByRole } = render(<Spinner />);
    const mark = getByRole("status").querySelector("svg");
    expect(mark?.getAttribute("aria-hidden")).toBe("true");
    expect(mark?.querySelectorAll(".page-loading-stroke")).toHaveLength(8);
    expect(queryAllByRole("status")).toHaveLength(1);
  });

  it("falls back to a screen-reader-only label when no visible label", () => {
    const { getByText } = render(<Spinner srLabel="Installing" />);
    expect(getByText("Installing").className).toContain("sr-only");
  });

  it("pairs the full-screen mark with a decorative wordmark and one loading status", () => {
    const { getAllByRole, getByRole, getByText } = render(<Spinner variant="full-screen" label="Loading…" aria-label="Loading page" />);
    const status = getByRole("status", { name: "Loading page" });
    expect(getAllByRole("status")).toHaveLength(1);
    const wordmark = getByText("agentsfleet");
    expect(status.contains(wordmark)).toBe(true);
    expect(wordmark.closest('[aria-hidden="true"]')?.querySelectorAll(".guffy-loader svg")).toHaveLength(1);
    expect(getByText("Loading…").closest('[aria-hidden="true"]')).toBeNull();
  });
});

it("keeps the conversation sprite mounted and shares its stylesheet when work settles", () => {
  const view = render(<><PixelGuffy motion="active" /><PixelGuffy motion="still" /></>);
  const sprite = view.container.querySelector('[data-motion="active"]');
  expect(sprite?.getAttribute("aria-hidden")).toBe("true");
  const sheets = () => document.querySelectorAll('style[data-href="agentsfleet-mini-guffy"]');
  expect(sheets()).toHaveLength(1);
  const sheet = sheets()[0];

  view.rerender(<><PixelGuffy motion="still" /><PixelGuffy motion="still" /></>);
  expect(view.container.querySelector('[data-motion="still"]')).toBe(sprite);
  expect(sheets()).toHaveLength(1);
  expect(sheets()[0]).toBe(sheet);
  expect(view.queryByRole("status")).toBeNull();
});
