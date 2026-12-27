import { bindSetup } from "../lib/agent-setup";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import Fleets from "./Fleets";
import { GuideFooter } from "../components/SiteFooter";

it("explains authorization, sending a job, retrieving replies, and reading saved memory", () => {
  render(<Fleets />);
  expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Talk to your fleet from your AI app");
  expect(screen.getByRole("region", { name: "Connect to your workspace" })).toHaveTextContent("Bearer <api_key>");
  const job = screen.getByRole("region", { name: "Send a job and read the reply" });
  expect(job).toHaveTextContent("POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages");
  expect(job).toHaveTextContent("GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages");
  expect(job).toHaveTextContent("turn_id");
  expect(job).toHaveTextContent("operation_id");
  expect(screen.getByRole("region", { name: "Read saved notes" })).toHaveTextContent("/{fleet_id}/memories");
  expect(screen.getByRole("link", { name: "OpenAPI specification" })).toHaveAttribute("href", "/openapi.json");
});

it("offers the same agent guides, creator and community in the static guide footer", () => {
  render(<GuideFooter />);
  expect(screen.getByRole("link", { name: "llms.txt" })).toHaveAttribute("href", "/llms.txt");
  expect(screen.getByRole("link", { name: "llms-full.txt" })).toHaveAttribute("type", "text/plain");
  expect(screen.getByRole("link", { name: "Created by @indykish" })).toHaveAttribute("href", "https://github.com/indykish");
  expect(screen.getByRole("link", { name: "Source on GitHub" })).toHaveAttribute("href", "https://github.com/agentsfleet/agentsfleet");
  expect(screen.getByRole("link", { name: "Join agentsfleet on Discord" })).toHaveAttribute("href", "https://discord.gg/H9hH2nqQjh");
});

it("copies setup instructions and keeps the installer separate", async () => {
  render(<Fleets />);
  expect(screen.getByText(/Connect me to agentsfleet in this app/)).toHaveTextContent("https://agentsfleet.net/agents");
  expect(screen.getByText("curl -fsSL https://agentsfleet.dev | bash")).toBeVisible();
  expect(screen.getByText("Manual setup", { selector: "summary" })).toBeVisible();
});

it("shows the copy result and only valid manual values", async () => {
  render(<Fleets />);
  const writeText = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error());
  const original = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  const url = "https://demo.example/mcp";
  const read = vi.fn().mockRejectedValueOnce(new Error()).mockResolvedValueOnce(new Response(null, { status: 404 }))
    .mockResolvedValueOnce(Response.json({})).mockResolvedValueOnce(Response.json({ resource: url }));
  vi.stubGlobal("fetch", read);
  try {
    bindSetup(document);
    const copy = screen.getByRole("button", { name: "Copy setup prompt" });
    fireEvent.click(copy);
    await screen.findByText(/Setup prompt copied/);
    expect(writeText).toHaveBeenCalledWith(screen.getByText(/Connect me to agentsfleet/).textContent);
    fireEvent.click(copy);
    await screen.findByText(/Couldn’t copy/);
    const details = document.querySelector("details");
    if (!details) throw new Error("Missing manual setup");
    for (let i = 1; i <= 4; i++) {
      fireEvent.click(screen.getByText("Manual setup"));
      await waitFor(() => expect(read).toHaveBeenCalledTimes(i));
      if (i < 4) {
        expect(screen.queryByRole("button", {name: "Claude Code"})).toBeNull();
        fireEvent.click(screen.getByText("Manual setup"));
        await new Promise(resolve => setTimeout(resolve, 0));
      }
    }
    expect(await screen.findByText(url)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Claude Code" }));
    expect(screen.getByText(/claude mcp add/)).toHaveTextContent(url);
    bindSetup(new DOMParser().parseFromString("<button data-copy></button>", "text/html"));
    copy.parentElement?.previousElementSibling?.remove();
    fireEvent.click(copy);
    expect(writeText).toHaveBeenCalledTimes(2);
  } finally {
    vi.unstubAllGlobals();
    if (original) Object.defineProperty(navigator, "clipboard", original);
    else Reflect.deleteProperty(navigator, "clipboard");
  }
});

it("cancels discovery when leaving or closing manual setup", async () => {
  render(<Fleets />);
  let resolveFirst: (value: Response) => void;
  const first = new Promise<Response>(resolve => { resolveFirst = resolve; });
  const read = vi.fn().mockReturnValueOnce(first).mockReturnValueOnce(new Promise(() => {}));
  vi.stubGlobal("fetch", read);
  try {
    bindSetup(document);
    const toggle = screen.getByText("Manual setup");
    fireEvent.click(toggle);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    const signal = read.mock.calls[0][1].signal;
    fireEvent.click(toggle);
    await waitFor(() => expect(signal.aborted).toBe(true));
    fireEvent.click(toggle);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    const stale = Response.json({resource: "https://old.example.test/mcp"});
    await waitFor(() => resolveFirst(stale));
    await waitFor(() => expect(stale.bodyUsed).toBe(true));
    expect(screen.queryByRole("button", {name: "Claude Code"})).toBeNull();
    window.dispatchEvent(new Event("pagehide"));
    expect(read.mock.calls[1][1].signal.aborted).toBe(true);
  } finally {
    vi.unstubAllGlobals();
  }
});
