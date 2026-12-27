import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import { Card } from "./Card";

describe("Card", () => {
  it("renders children inside an <article> by default", () => {
    const { container } = render(
      <Card>
        <p>Hello card</p>
      </Card>,
    );
    expect(container.firstChild?.nodeName).toBe("ARTICLE");
    expect(screen.getByText("Hello card")).toBeInTheDocument();
  });

  it("does not render the popular badge when not featured", () => {
    render(<Card>Content</Card>);
    expect(screen.queryByText("Popular")).not.toBeInTheDocument();
  });

  it("renders the default 'Popular' badge when featured", () => {
    render(<Card featured>Featured</Card>);
    expect(screen.getByText("Popular")).toBeInTheDocument();
  });

  it("overrides the badge label via badgeLabel prop", () => {
    render(<Card featured badgeLabel="Best value">Featured</Card>);
    expect(screen.getByText("Best value")).toBeInTheDocument();
    expect(screen.queryByText("Popular")).not.toBeInTheDocument();
  });

  it("asChild renders the provided child as root (preserves Card classes)", () => {
    const { container } = render(
      <Card asChild>
        <section data-testid="as-section">content</section>
      </Card>,
    );
    const section = container.firstChild as HTMLElement;
    expect(section.tagName).toBe("SECTION");
    expect(section.className).toContain("rounded-md");
  });
});
