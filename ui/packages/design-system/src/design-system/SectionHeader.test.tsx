import { describe, expect, it } from "vitest";
import { render, screen, within } from "@testing-library/react";
import { SectionHeader } from "./SectionHeader";

describe("SectionHeader", () => {
  it("renders without an empty action wrapper", () => {
    const { container } = render(<SectionHeader>Manage events</SectionHeader>);

    expect(screen.getByRole("heading", { level: 2, name: "Manage events" })).toBeInTheDocument();
    expect(container.firstElementChild?.children).toHaveLength(1);
  });

  it("renders a zero count as an inline badge inside the heading", () => {
    render(<SectionHeader count={0}>Your models</SectionHeader>);

    const heading = screen.getByRole("heading", { level: 2, name: /^Your models\s*0$/ });
    const count = within(heading).getByText("0");
    expect(count.tagName).toBe("SPAN");
    expect(count).toHaveClass("min-w-6", "justify-center", "tabular-nums");
  });

  it("keeps the description with its label when a caller requests paragraph semantics", () => {
    const ref = {current: null as HTMLDivElement | null};
    render(<SectionHeader ref={ref} as="p" description="Devices currently signed in to your account.">
      Active sessions
    </SectionHeader>);
    const label = screen.getByText("Active sessions");
    expect(label.tagName).toBe("P");
    expect(screen.queryByRole("heading")).not.toBeInTheDocument();
    expect(label.parentElement).toContainElement(screen.getByText("Devices currently signed in to your account."));
    expect(ref.current).toContainElement(label);
  });
});
