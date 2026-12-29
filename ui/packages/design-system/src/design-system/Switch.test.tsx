import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { SwitchIndicator } from "./Switch";

describe("Switch", () => {
  it("shares the switch appearance with a non-interactive menu indicator", () => {
    const view = render(<SwitchIndicator checked={false} />);
    const indicator = view.container.firstElementChild;
    expect(indicator).toHaveAttribute("aria-hidden", "true");
    expect(indicator).toHaveAttribute("data-state", "unchecked");
    expect(screen.queryByRole("switch")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
    view.rerender(<SwitchIndicator checked />);
    expect(indicator).toHaveAttribute("data-state", "checked");
    expect(indicator?.firstElementChild).toHaveAttribute("data-state", "checked");
  });
});
