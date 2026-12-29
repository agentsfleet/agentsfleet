import { bindSetup } from "../lib/agent-setup";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import Fleets from "./Fleets";

it("keeps the setup prompt separate from the terminal installer", () => {
  render(<Fleets />);
  expect(screen.getByText(/Connect me to agentsfleet in this app/)).toHaveTextContent("https://agentsfleet.net/agents");
  expect(screen.getByText("curl -fsSL https://agentsfleet.dev | bash")).toBeVisible();
  expect(screen.getByText("Manual setup", { selector: "summary" })).toBeVisible();
  const firstReply = screen.getByRole("region", { name: "Check your first reply" });
  const developer = screen.getByRole("region", { name: "Build with the workspace API" });
  expect(firstReply.compareDocumentPosition(developer)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  expect(firstReply).toHaveTextContent("choose Deny");
  expect(firstReply).toHaveTextContent("same question and reply");
  expect(screen.getByRole("link", { name: "Setup guide" })).toHaveAttribute("href", "https://docs.agentsfleet.net/ai-apps");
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

    const manual = document.querySelector<HTMLButtonElement>("[data-options] button[data-copy]");
    if (!manual) throw new Error("Missing manual copy action");
    let complete!: () => void;
    const delayed = new Promise<void>(resolve => { complete = resolve; });
    writeText.mockReturnValueOnce(delayed);
    fireEvent.click(manual);
    expect(writeText).toHaveBeenLastCalledWith(expect.stringContaining("claude mcp add"));
    fireEvent.click(screen.getByRole("button", { name: "Grok Build" }));
    complete();
    await delayed;
    expect(screen.queryByText("Copied")).toBeNull();

    writeText.mockRejectedValueOnce(new Error("blocked"));
    fireEvent.click(manual);
    await waitFor(() => expect(manual).toHaveAttribute("data-copy-error"));
    fireEvent.click(screen.getByRole("button", { name: "Claude Code" }));
    expect(manual).not.toHaveAttribute("data-copy-error");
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
