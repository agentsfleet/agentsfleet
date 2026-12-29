import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { TooltipProvider } from "@agentsfleet/design-system";
import { GET } from "@/app/api/ai-apps/route";
import { AiSetupProvider, AiSetup } from "@/components/ai-apps/AiSetup";
import { captureProductEvent } from "@/lib/analytics/posthog";

vi.mock("@/lib/analytics/posthog", () => ({ captureProductEvent: vi.fn() }));
const resource = "https://mcp-dev.example.test/mcp";
const prompt = "Connect me to agentsfleet in this app using https://agentsfleet.net/agents. Let me approve access and choose a fleet. Then ask it “What can you help me with?” and show me its reply. Use only this deployment’s MCP server: " + resource;
const request = new Request("https://app.example/api/ai-apps");

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("logs why the address could not be read", async () => {
  const log = vi.spyOn(process.stderr, "write").mockReturnValue(true);
  const read = vi.fn().mockResolvedValueOnce(Response.json({resource, secret: "ignored"}))
    .mockResolvedValueOnce(new Response(null, {status: 404}))
    .mockResolvedValueOnce(Response.json({resource: resource + "?secret"}))
    .mockResolvedValueOnce(new Response("bad JSON"))
    .mockRejectedValueOnce(new Error("secret"))
    .mockResolvedValueOnce(new Response(null, {status: 503}));
  vi.stubGlobal("fetch", read);
  expect(await (await GET(request)).json()).toEqual({resource});
  expect(String(read.mock.calls[0]?.[0])).toMatch(/\/.well-known\/oauth-protected-resource$/);
  expect((await GET(request)).status).toBe(404);
  expect(log).not.toHaveBeenCalled();
  for (const reason of ["malformed", "malformed", "unreachable", "unreachable"]) {
    expect((await GET(request)).status).toBe(502);
    expect(log).toHaveBeenLastCalledWith(JSON.stringify({level: "warn", event: "mcp_address_unreadable", reason}) + "\n");
  }
  expect(log).toHaveBeenCalledTimes(4);
});

function view() {
  return render(<TooltipProvider><AiSetupProvider><div>Dashboard</div>
    <AiSetup /><AiSetup inline />
  </AiSetupProvider></TooltipProvider>);
}

it("shows nothing without a published address", async () => {
  const read = vi.fn().mockResolvedValueOnce(new Response(null, {status: 404}))
    .mockResolvedValueOnce(Response.json({resource: "file:///wrong"}))
    .mockRejectedValueOnce(new Error("lost"));
  vi.stubGlobal("fetch", read);
  for (let i = 1; i <= 3; i++) {
    await act(async () => {view();});
    expect(read).toHaveBeenCalledTimes(i);
    expect(screen.queryByRole("button")).toBeNull();
    cleanup();
  }
  const pending = Promise.withResolvers<Response>();
  read.mockReturnValueOnce(pending.promise);
  const mounted = view();
  expect(screen.getByText("Dashboard")).toBeTruthy();
  mounted.unmount();
  expect(read.mock.calls[3]?.[1].signal.aborted).toBe(true);
});

it("the setup event carries only the app", async () => {
  const write = vi.fn().mockRejectedValueOnce(new Error("blocked")).mockResolvedValue(undefined);
  const original = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", {value: { writeText: write }, configurable: true});
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({resource})));
  try {
    const basic = view();
    fireEvent.click(await screen.findByRole("button", {name: "Copy prompt — Connect your AI agent"}));
    expect(await screen.findByText(/Couldn’t copy/)).toBeTruthy();
    expect(screen.getByText(prompt).closest("details")).toBeNull();
    expect(captureProductEvent).not.toHaveBeenCalled();
    basic.unmount();
    view();
    fireEvent.click(await screen.findByRole("button", {name: "Copy prompt — Connect your AI agent"}));
    expect(await screen.findByText("Copied. Paste into your AI app.")).toBeTruthy();
    const summary = screen.getByText("Show prompt");
    expect(summary.closest("details")?.open).toBe(false);
    fireEvent.click(summary);
    expect(summary.closest("details")?.open).toBe(true);
    expect(screen.getByText(prompt)).toBeTruthy();
    expect(write).toHaveBeenLastCalledWith(prompt);
    expect(captureProductEvent).toHaveBeenCalledWith("ai_app_setup_used", {app: "other"});
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", {name: "Manual setup"}));
    expect(screen.getByText(resource)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", {name: "Copy server URL"}));
    await waitFor(() => expect(write).toHaveBeenLastCalledWith(resource));
    fireEvent.click(screen.getByRole("button", {name: "Grok Build"}));
    fireEvent.click(screen.getByRole("button", {name: "Copy configuration"}));
    await waitFor(() => expect(captureProductEvent).toHaveBeenLastCalledWith("ai_app_setup_used", {app: "grok_build"}));
    expect(write).toHaveBeenLastCalledWith('"agentsfleet": {"url": "' + resource + '"}');
    fireEvent.click(screen.getByRole("button", {name: "Claude Code"}));
    expect(screen.getByText("Copy command")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", {name: "Copy prompt — Connect your AI agent"}));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(write).toHaveBeenCalledTimes(4);
    expect(captureProductEvent).toHaveBeenCalledTimes(3);
    fireEvent.click(screen.getByRole("button", {name: "Connect your AI app"}));
    expect(screen.getByText(resource)).toBeTruthy();
  } finally {
    if (original) Object.defineProperty(navigator, "clipboard", original);
    else Reflect.deleteProperty(navigator, "clipboard");
  }
});

it.each(["success", "failure"])("discards a delayed copy %s after switching apps", async result => {
  const original = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  const write = vi.fn();
  Object.defineProperty(navigator, "clipboard", {value: {writeText: write}, configurable: true});
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({resource})));
  try {
    view();
    fireEvent.click(await screen.findByRole("button", {name: "Connect your AI app"}));
    const delayed = Promise.withResolvers<void>();
    write.mockReturnValueOnce(delayed.promise);
    fireEvent.click(screen.getByRole("button", {name: "Claude Code"}));
    fireEvent.click(screen.getByRole("button", {name: "Copy command"}));
    expect(write).toHaveBeenLastCalledWith(expect.stringContaining("claude mcp add"));
    fireEvent.click(screen.getByRole("button", {name: "Grok Build"}));
    await act(async () => {
      if (result === "success") delayed.resolve();
      else delayed.reject(new Error("blocked"));
    });
    expect(screen.getByRole("button", {name: "Copy configuration"})).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("");
  } finally {
    if (original) Object.defineProperty(navigator, "clipboard", original);
    else Reflect.deleteProperty(navigator, "clipboard");
  }
});
