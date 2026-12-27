import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";

import { WakePulse } from "./WakePulse";

describe("WakePulse", () => {
  it("renders a span by default", () => {
    const { container } = render(<WakePulse live={true}>x</WakePulse>);
    expect(container.firstElementChild?.tagName).toBe("SPAN");
  });

  it("composes onto the child when asChild=true", () => {
    const { container } = render(
      <WakePulse asChild live={true}>
        <button type="button">go</button>
      </WakePulse>,
    );
    const btn = container.querySelector("button");
    expect(btn).not.toBeNull();
    expect(btn!.hasAttribute("data-live")).toBe(true);
    expect(container.querySelectorAll("span")).toHaveLength(0);
  });

  it("toggles data-live across re-renders", () => {
    const { container, rerender } = render(<WakePulse live={true} />);
    expect(
      (container.firstElementChild as HTMLElement).hasAttribute("data-live"),
    ).toBe(true);
    rerender(<WakePulse live={false} />);
    expect(
      (container.firstElementChild as HTMLElement).hasAttribute("data-live"),
    ).toBe(false);
  });
});
