import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import InstallBlock from "./InstallBlock";

const defaultProps = {
  title: "Install Agentctl",
  command: "curl -fsSL https://agentsfleet.dev | bash",
  actions: [
    { label: "Install now", to: "https://docs.agentsfleet.net/quickstart" },
    { label: "Read the docs", to: "https://docs.agentsfleet.net", variant: "ghost" as const },
    { label: "Setup dashboard", to: "https://app.agentsfleet.net", variant: "double-border" as const },
  ],
};

function renderBlock(props = defaultProps) {
  return render(<InstallBlock {...props} />);
}

describe("InstallBlock", () => {
  it("renders the bordered container, heading, and copyable terminal block", () => {
    const { container } = renderBlock();
    const root = container.firstElementChild as HTMLElement | null;
    expect(root?.className).toContain("border");
    expect(root?.className).toContain("rounded-md");

    expect(
      screen.getByRole("heading", { level: 2, name: "Install Agentctl" }),
    ).toBeInTheDocument();

    const terminal = screen.getByLabelText("Install Agentctl command");
    expect(terminal).toBeInTheDocument();
    expect(terminal).toHaveTextContent(/curl -fsSL https:\/\/agentsfleet\.dev \| bash/);
    expect(container.querySelector("pre")).toHaveAttribute("data-command", defaultProps.command);
    expect(screen.getByTestId("copy-btn")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /copy command/i })).toBeInTheDocument();
  });

  it("renders action links in a flex-wrap row with default and per-variant styles", () => {
    const { container } = renderBlock();
    const actionsRow = container.querySelector("[class*='flex-wrap']");
    expect(actionsRow).toBeInTheDocument();
    expect(actionsRow?.querySelectorAll("a")).toHaveLength(3);

    const primary = screen.getByRole("link", { name: "Install now" });
    expect(primary).toHaveAttribute("href", "https://docs.agentsfleet.net/quickstart");
    expect(primary).not.toHaveAttribute("target");
    expect(primary).not.toHaveAttribute("rel");
    expect(primary.className).toContain("text-cta-foreground");
    expect(primary.className).not.toContain("bg-transparent");

    const ghost = screen.getByRole("link", { name: "Read the docs" });
    expect(ghost.className).toContain("bg-transparent");
    expect(ghost.className).toContain("text-muted-foreground");

    const double = screen.getByRole("link", { name: "Setup dashboard" });
    expect(double.className).toContain("border-2");
    expect(double.className).toContain("border-primary");
    expect(double.className).toContain("bg-transparent");
  });

  it("external=true adds target=_blank + rel=noopener noreferrer", () => {
    render(
      <InstallBlock
        title="X"
        command="echo x"
        actions={[{ label: "Docs", to: "https://example.com", external: true }]}
      />,
    );
    const link = screen.getByRole("link", { name: "Docs" });
    expect(link).toHaveAttribute("target", "_blank");
    expect(link).toHaveAttribute("rel", "noopener noreferrer");
  });
});
