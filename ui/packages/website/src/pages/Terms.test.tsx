import { render, screen } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import Terms from "./Terms";
import { SUPPORT_EMAIL } from "../lib/contact";

describe("Terms", () => {
  it("renders the heading", () => {
    render(<Terms />);
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent(/terms of service/i);
  });

  it("describes ongoing fleet work, authorized apps and model choices", () => {
    render(<Terms />);
    const overview = screen.getByRole("heading", { name: "2. Service description" }).nextElementSibling;
    expect(overview).toHaveTextContent("an AI agent with an ongoing job in your workspace");
    expect(overview).toHaveTextContent("which connected apps it may use");
    expect(overview).toHaveTextContent("a model provided by agentsfleet or a supported model with your own provider key");
    expect(screen.getByText(/Last updated/)).toHaveTextContent("December 3, 2026");
  });

  it("states the approved starting price and own-key billing", () => {
    render(<Terms />);
    expect(screen.getByTestId("terms-page")).toHaveTextContent("Fleet runtime starts at $0.");
    expect(screen.getByTestId("terms-page")).not.toHaveTextContent(/included credit|credit included|\$25/i);
    expect(screen.getByTestId("terms-page")).toHaveTextContent("If you bring your own model key, your provider bills model usage directly.");
    expect(screen.getByTestId("terms-page")).not.toHaveTextContent(/early access|model credit|zero markup/i);
    expect(screen.getByTestId("terms-page")).not.toHaveTextContent(/enterprise tier/i);
  });

  it("renders contact email link sourced from SUPPORT_EMAIL", () => {
    render(<Terms />);
    expect(screen.getByRole("link", { name: SUPPORT_EMAIL })).toHaveAttribute(
      "href",
      `mailto:${SUPPORT_EMAIL}`,
    );
  });
});
