import { ResourceRow } from "./ResourceRow";
import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";

import {
  DashboardPanel,
  DashboardPanelContent,
  DashboardPanelDescription,
  DashboardPanelHeader,
  OutputPanel,
  DashboardPanelTitle,
} from "./DashboardPanel";
import { MetaGrid } from "./MetaGrid";
import { StatusPill } from "./StatusPill";
import { TerminalPanel } from "./TerminalPanel";

describe("dashboard primitives", () => {
  it("keeps output controls and code in the same panel", () => {
    const header = <button type="button">Copy output</button>;
    const {rerender} = render(<OutputPanel header={header}><code>Complete</code></OutputPanel>);
    const panel = screen.getByRole("button", {name: "Copy output"}).closest("[data-dashboard-panel]");
    expect(panel).toContainElement(screen.getByText("Complete"));
    rerender(<OutputPanel header={header} footer="exit 0"><code>Complete</code></OutputPanel>);
    expect(panel).toContainElement(screen.getByText("exit 0"));
  });

  it("preserves list semantics and accepts a compact standalone resource", () => {
    const {rerender} = render(<ul><ResourceRow icon="Key" actions="Revoke">Build key</ResourceRow></ul>);
    expect(screen.getByRole("listitem")).toHaveTextContent("Build key");
    rerender(<ResourceRow as="div" keepIcon density="compact" icon="Browser" actions="Sign out">Session</ResourceRow>);
    expect(screen.getByText("Browser")).toHaveClass("flex");
    expect(screen.queryByRole("listitem")).toBeNull();
    expect(screen.getByText("Session").parentElement).toHaveTextContent("Sign out");
  });

  it("renders a dashboard panel with header and content slots", () => {
    render(
      <DashboardPanel data-testid="panel">
        <DashboardPanelHeader>
          <div>
            <DashboardPanelTitle>Panel title</DashboardPanelTitle>
            <DashboardPanelDescription>Panel copy</DashboardPanelDescription>
          </div>
        </DashboardPanelHeader>
        <DashboardPanelContent>Panel body</DashboardPanelContent>
      </DashboardPanel>,
    );

    expect(screen.getByTestId("panel")).toHaveAttribute("data-dashboard-panel", "");
    expect(screen.getByTestId("panel").className).toContain("bg-card");
    expect(screen.getByRole("heading", { level: 2, name: "Panel title" })).toBeTruthy();
    expect(screen.getByText("Panel copy")).toBeTruthy();
    expect(screen.getByText("Panel body")).toBeTruthy();
  });

  it("renders a meta grid with tokenized labels", () => {
    render(<MetaGrid items={[{ label: "Credential", value: "GITHUB_TOKEN" }]} />);
    expect(screen.getByText("Credential").className).toContain("font-sans");
    expect(screen.getByText("GITHUB_TOKEN")).toBeTruthy();
  });

  it("renders status pills by variant", () => {
    render(<StatusPill variant="warning">Token required</StatusPill>);
    const pill = screen.getByText("Token required");
    expect(pill).toHaveAttribute("data-variant", "warning");
    expect(pill.className).toContain("text-warning");
  });

  it("uses a neutral status without a dot when no variant is selected", () => {
    render(<StatusPill>Not started</StatusPill>);
    const pill = screen.getByText("Not started");
    expect(pill).toHaveAttribute("data-variant", "neutral");
    expect(pill).toHaveClass("bg-secondary", "text-muted-foreground");
    expect(pill.querySelector("span.rounded-full")).toBeNull();
  });

  it("renders a status pill with a status dot", () => {
    render(
      <StatusPill variant="success" dot>
        Connected
      </StatusPill>,
    );
    const pill = screen.getByText("Connected");
    expect(pill).toHaveAttribute("data-variant", "success");
    expect(pill.querySelector("span.rounded-full")).toBeTruthy(); // dot branch
  });

  it("renders a bordered meta grid", () => {
    render(<MetaGrid bordered items={[{ label: "Account", value: "managed" }]} />);
    expect(screen.getByText("Account").closest("dl")?.className).toContain("border-t");
  });

  it("renders a dashboard panel as a child element via asChild (Slot)", () => {
    render(
      <DashboardPanel asChild>
        <section data-testid="as-child">panel as section</section>
      </DashboardPanel>,
    );
    const el = screen.getByTestId("as-child");
    expect(el.nodeName).toBe("SECTION");
    expect(el).toHaveAttribute("data-dashboard-panel", "");
  });

  it("renders terminal chrome without a tag", () => {
    render(<TerminalPanel title="vault">body only</TerminalPanel>);
    expect(screen.getByText("body only")).toBeTruthy();
    expect(screen.queryByText("write-only")).toBeNull(); // tag null branch
  });

  it("renders terminal chrome with title and tag", () => {
    render(
      <TerminalPanel title="vault" tag="write-only">
        terminal body
      </TerminalPanel>,
    );
    expect(screen.getByText("terminal body").parentElement).toHaveAttribute(
      "data-terminal-panel",
      "",
    );
    expect(screen.getByText("vault")).toBeTruthy();
    expect(screen.getByText("write-only")).toBeTruthy();
    expect(screen.getByText("terminal body")).toBeTruthy();
  });
});
