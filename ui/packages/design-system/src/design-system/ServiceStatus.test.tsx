import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { ServiceStatus } from "./ServiceStatus";

it("announces the status as text and keeps its dot out of the accessible name", () => {
  render(<ServiceStatus className="custom">Not connected</ServiceStatus>);
  const status = screen.getByText("Not connected");
  expect(status).toHaveAttribute("aria-live", "polite");
  expect(status).toHaveClass("custom", "text-muted-foreground");
  expect(status.querySelector("[aria-hidden='true']")).toHaveClass("bg-current");
});

it("colours only the dot for success, and the text for an error", () => {
  render(<>
    <ServiceStatus tone="success">Connected</ServiceStatus>
    <ServiceStatus tone="error">Sign-in failed</ServiceStatus>
  </>);
  const connected = screen.getByText("Connected");
  expect(connected).toHaveClass("text-muted-foreground");
  expect(connected.querySelector("[aria-hidden='true']")).toHaveClass("bg-success");
  expect(screen.getByText("Sign-in failed")).toHaveClass("text-destructive");
});
