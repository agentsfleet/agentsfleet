import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { Button } from "./Button";

describe("Button", () => {
  it("renders as <button type=button> by default", () => {
    render(<Button>Click</Button>);
    const btn = screen.getByRole("button", { name: "Click" });
    expect(btn.tagName).toBe("BUTTON");
    expect(btn).toHaveAttribute("type", "button");
  });

  it("asChild renders the provided child (e.g. <a>) with merged button classes and no type attribute", () => {
    render(
      <Button asChild variant="ghost">
        <a href="/docs" target="_blank" rel="noopener noreferrer">
          Docs
        </a>
      </Button>,
    );
    const link = screen.getByRole("link", { name: "Docs" });
    expect(link.tagName).toBe("A");
    expect(link).toHaveAttribute("href", "/docs");
    expect(link).not.toHaveAttribute("type");
    expect(link.className).toContain("bg-transparent");
    expect(link.className).toContain("text-muted-foreground");
  });
});
