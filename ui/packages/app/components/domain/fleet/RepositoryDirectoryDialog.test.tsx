import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, act } from "@testing-library/react";
import { WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { fetcher } from "@/tests/helpers/repository-fetch";
import { RepositoryDirectoryDialog } from "./RepositoryDirectoryDialog";

describe("RepositoryDirectoryDialog", () => {
  it.each([true, false])("requires a fresh review if a checkout arrives while confirming removal (connected=%s)", async connected => {
    fetcher.mockResolvedValueOnce(response({connected, next_cursor: null, items: []}));
    const commit = vi.fn();
    const saved = [{provider: "github" as const, repository: "org/app", base_branch: "main"}];
    const props = {open: true, onOpenChange: vi.fn(), workspace: WORKSPACE, mode: "existing" as const, onCommit: commit};
    const view = render(<RepositoryDirectoryDialog {...props} selected={saved} />);
    fireEvent.click(await screen.findByLabelText("org/app"));
    fireEvent.click(screen.getByRole("button", {name: "Done"}));
    const confirm = screen.getByRole("button", {name: "Confirm removal"});
    const updated = [...saved, {provider: "github" as const, repository: "org/web", base_branch: "next"}];
    view.rerender(<RepositoryDirectoryDialog {...props} selected={updated} />);
    expect(confirm.isConnected).toBe(false);
    const form = screen.getByLabelText("org/app").closest("form");
    if (!form) throw new Error("Missing repository selection form");
    fireEvent.submit(form);
    expect(commit).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", {name: "Review saved repositories"}));
    fireEvent.click(screen.getByRole("button", {name: "Done"}));
    await waitFor(() => expect(commit).toHaveBeenCalledWith(updated));
  });

  it("allows selecting more than 50 repositories across providers when folder names stay unique", async () => {
    const otherRepositories = Array.from({length: 49}, (_, index) => `team/repo-${index}`);
    fetcher.mockResolvedValueOnce(response({connected: true, next_cursor: null,
      items: ["alpha", "beta"].map(name => ({full_name: "org/" + name, default_branch: "main", private: false}))}));
    const commit = vi.fn();
    render(<RepositoryDirectoryDialog open onOpenChange={vi.fn()} workspace={WORKSPACE}
      selected={[]} otherRepositories={otherRepositories} mode="existing" onCommit={commit} />);
    fireEvent.click(await screen.findByLabelText("org/alpha"));
    fireEvent.click(screen.getByLabelText("org/beta"));
    const done = screen.getByRole("button", {name: "Done"});
    expect(done.hasAttribute("disabled")).toBe(false);
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.click(done);
    await waitFor(() => expect(commit).toHaveBeenCalledWith([
      {provider: "github", repository: "org/alpha", base_branch: null},
      {provider: "github", repository: "org/beta", base_branch: null},
    ]));
  });

  it("cancels a pending page when switching workspaces and keeps the new workspace's results", async () => {
    const next = Promise.withResolvers<Response>();
    const page = (name: string, cursor: string | null) => response({connected: true, next_cursor: cursor,
      items: [{full_name: name, default_branch: "main", private: true}]});
    fetcher.mockResolvedValueOnce(page("org/first", "page2"))
      .mockReturnValueOnce(next.promise)
      .mockResolvedValueOnce(page("team/new", null));
    const props = {open: true, onOpenChange: vi.fn(), selected: [], mode: "draft" as const, onCommit: vi.fn()};
    const view = render(<RepositoryDirectoryDialog {...props} workspace={WORKSPACE} />);
    fireEvent.click(await screen.findByRole("button", {name: "Load more repositories"}));
    const signal = fetcher.mock.calls[1]?.[1]?.signal;
    expect(signal?.aborted).toBe(false);
    view.rerender(<RepositoryDirectoryDialog {...props} workspace="0199a801-1000-7000-8000-000000000099" />);
    expect(signal?.aborted).toBe(true);
    await screen.findByLabelText("team/new");
    await act(async () => next.resolve(page("org/private", null)));
    expect(screen.getByLabelText("team/new")).toBeTruthy();
    expect(screen.queryByLabelText("org/private")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("pages a search, keeps its picks and rejects duplicate folders across providers", async () => {
    const directory = (name: string, cursor: string | null) => response({connected: true, next_cursor: cursor,
      items: [{full_name: name, default_branch: "main", private: true}]});
    fetcher.mockResolvedValueOnce(directory("org/core", "1"))
      .mockResolvedValueOnce(directory("org/api", "2"))
      .mockResolvedValueOnce(directory("org/api-docs", null));
    render(<RepositoryDirectoryDialog open onOpenChange={vi.fn()} workspace={WORKSPACE}
      selected={[]} otherRepositories={["team/API"]} mode="existing" onCommit={vi.fn()} />);
    const input = await screen.findByRole("searchbox");
    fireEvent.change(input, {target: {value: "api"}});
    const api = await screen.findByLabelText("org/api");
    fireEvent.click(api);
    expect(screen.getByRole("alert").textContent).toContain("folder");
    fireEvent.click(api);
    fireEvent.click(screen.getByRole("button", {name: "Load more repositories"}));
    fireEvent.click(await screen.findByLabelText("org/api-docs"));
    expect(fetcher.mock.calls[2]?.[0]).toContain("q=api");
    expect(fetcher.mock.calls[2]?.[0]).toContain("cursor=2");
    fireEvent.change(input, {target: {value: ""}});
    expect(screen.getByLabelText("org/api-docs").getAttribute("aria-checked")).toBe("true");
  });

  it("filters repositories without losing checked selections, supports keyboard navigation, pagination, and commits", async () => {
    fetcher
      .mockResolvedValueOnce(
        response({
          connected: true,
          items: [
            { full_name: "acme/alpha", default_branch: "main", private: false },
            { full_name: "acme/beta", default_branch: "main", private: true },
          ],
          next_cursor: "page2",
        }),
      )
      .mockResolvedValueOnce(
        response({
          connected: true,
          items: [{ full_name: "acme/gamma", default_branch: "develop", private: false }],
          next_cursor: null,
        }),
      );
    const onCommit = vi.fn().mockResolvedValue(null);
    const onOpenChange = vi.fn();
    const onStatus = vi.fn();

    render(
      <RepositoryDirectoryDialog
        open
        onOpenChange={onOpenChange}
        workspace={WORKSPACE}
        selected={[{ provider: "github", repository: "acme/alpha", base_branch: "release" }]}
        mode="draft"
        onCommit={onCommit}
        onConnectionStatus={onStatus}
      />,
    );

    const search = await screen.findByRole("searchbox", { name: "Search GitHub repositories" });
    const more = await screen.findByRole("button", { name: "Load more repositories" });
    expect(onStatus).toHaveBeenCalledWith(true);
    // Load page 2.
    fireEvent.click(more);
    await screen.findByLabelText("acme/gamma");

    // Keyboard: Enter / Down from search moves to first checkbox; Up returns to search.
    fireEvent.keyDown(search, { key: "ArrowUp" });
    expect(document.activeElement).toBe(screen.getByLabelText("acme/gamma"));
    fireEvent.keyDown(search, { key: "ArrowDown" });
    const alphaBox = screen.getByLabelText("acme/alpha");
    expect(document.activeElement).toBe(alphaBox);
    expect(fireEvent.keyDown(alphaBox, {key: " "})).toBe(true);
    fireEvent.keyDown(alphaBox, { key: "ArrowDown" });
    expect(document.activeElement).toBe(screen.getByLabelText("acme/beta"));
    fireEvent.keyDown(screen.getByLabelText("acme/beta"), { key: "ArrowUp" });
    expect(document.activeElement).toBe(alphaBox);
    fireEvent.keyDown(alphaBox, { key: "ArrowUp" });
    expect(document.activeElement).toBe(search);

    // Filter to gamma, check it, verify alpha stays checked when clearing filter.
    fireEvent.change(search, { target: { value: "gamma" } });
    expect(screen.queryByLabelText("acme/alpha")).toBeNull();
    fireEvent.click(screen.getByLabelText("acme/gamma"));
    fireEvent.change(search, { target: { value: "nonexistent" } });
    fireEvent.keyDown(search, {key: "ArrowDown"});
    expect(screen.getByRole("status").textContent).toContain("No matching repositories.");
    fireEvent.change(search, { target: { value: "" } });
    expect(screen.getByLabelText("acme/alpha").getAttribute("aria-checked")).toBe("true");
    expect(screen.getByLabelText("acme/gamma").getAttribute("aria-checked")).toBe("true");

    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    await waitFor(() =>
      expect(onCommit).toHaveBeenCalledWith([
        { provider: "github", repository: "acme/alpha", base_branch: "release" },
        { provider: "github", repository: "acme/gamma", base_branch: null },
      ]),
    );
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it.each([
    [false, "Connect a repository provider"],
    [true, "Manage repository access"],
  ] as const)("offers direct setup for connected=%s without mounting an empty dialog", async (connected, label) => {
    fetcher.mockResolvedValueOnce(response({connected, items: [], next_cursor: null}));
    render(<RepositoryDirectoryDialog open onOpenChange={vi.fn()} workspace={WORKSPACE} selected={[]}
      mode="draft" onCommit={vi.fn()} />);
    expect(screen.queryByRole("dialog")).toBeNull();
    const setup = await screen.findByRole("link", {name: label});
    expect(setup.getAttribute("href")).toBe(`/settings/apps?workspace_id=${WORKSPACE}`);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("reuses the ready first page on focus and open", async () => {
    fetcher.mockResolvedValueOnce(response({connected: true, next_cursor: null,
      items: [{full_name: "acme/alpha", default_branch: "main", private: false}]}));
    const dialog = (open: boolean) => <RepositoryDirectoryDialog open={open} onOpenChange={vi.fn()}
      workspace={WORKSPACE} selected={[]} mode="draft" onCommit={vi.fn()}
      trigger={loading => <button disabled={loading}>Choose</button>} />;
    const {rerender} = render(dialog(false));
    await waitFor(() => expect(screen.getByRole("button", {name: "Choose"}).hasAttribute("disabled")).toBe(false));
    fireEvent.focus(window);
    rerender(dialog(true));
    await screen.findByRole("checkbox", {name: "acme/alpha"});
    expect(fetcher).toHaveBeenCalledTimes(1);
  });

  it.each(["search", "page"])("keeps pending choices through a disconnect during %s and a retry", async step => {
    const items = [{full_name: "org/app", default_branch: "main", private: false}];
    fetcher.mockResolvedValueOnce(response({connected: true, items, next_cursor: "more"}))
      .mockResolvedValueOnce(response({connected: false, items: [], next_cursor: null}))
      .mockResolvedValueOnce(response({connected: true, items, next_cursor: null}));
    const status = vi.fn();
    const commit = vi.fn();
    render(<RepositoryDirectoryDialog open onOpenChange={vi.fn()} workspace={WORKSPACE} selected={[]}
      mode="draft" onCommit={commit} onConnectionStatus={status} />);
    fireEvent.click(await screen.findByLabelText("org/app"));
    if (step === "search") fireEvent.change(screen.getByRole("searchbox"), {target: {value: "app"}});
    else fireEvent.click(screen.getByRole("button", {name: "Load more repositories"}));
    await screen.findByRole("link", {name: "Connect a repository provider"});
    expect(status).toHaveBeenLastCalledWith(false);
    expect(screen.getByLabelText("org/app").getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("button", {name: "Done"}).hasAttribute("disabled")).toBe(true);
    fireEvent.click(screen.getByRole("button", {name: "Try again"}));
    await waitFor(() => expect(status).toHaveBeenLastCalledWith(true));
    fireEvent.click(screen.getByRole("button", {name: "Done"}));
    expect(commit).toHaveBeenCalledWith([{provider: "github", repository: "org/app", base_branch: null}]);
  });

  it("retries a failed directory read without misreporting a missing connection", async () => {
    fetcher.mockResolvedValueOnce(response({user_message: "GitHub temporarily unavailable"}, 503))
      .mockResolvedValueOnce(response({connected: true, items: [], next_cursor: null}));
    render(<RepositoryDirectoryDialog open onOpenChange={vi.fn()} workspace={WORKSPACE} selected={[]}
      mode="draft" onCommit={vi.fn()} />);
    expect(await screen.findByText("GitHub temporarily unavailable")).toBeTruthy();
    expect(screen.queryByRole("link")).toBeNull();
    fireEvent.click(screen.getByRole("button", {name: "Try again"}));
    expect(await screen.findByRole("link", {name: "Manage repository access"})).toBeTruthy();
  });

  it("requires confirmation before removing repositories on an existing fleet and surfaces commit errors", async () => {
    fetcher.mockResolvedValueOnce(
      response({
        connected: true,
        items: [{ full_name: "acme/alpha", default_branch: "main", private: false }],
        next_cursor: null,
      }),
    );
    const onCommit = vi
      .fn()
      .mockResolvedValueOnce("GitHub repository removal failed")
      .mockRejectedValueOnce(new Error("network offline"))
      .mockResolvedValueOnce(null);

    render(
      <RepositoryDirectoryDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={[{ provider: "github", repository: "acme/alpha", base_branch: null }]}
        mode="existing"
        onCommit={onCommit}
      />,
    );

    const box = await screen.findByLabelText("acme/alpha");
    fireEvent.click(box);
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.getByRole("alert").textContent).toContain("Future runs of this fleet will skip acme/alpha");
    expect(onCommit).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Confirm removal" }));
    expect(await screen.findByText("GitHub repository removal failed")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));

    fireEvent.click(screen.getByRole("button", { name: "Confirm removal" }));
    expect(await screen.findByText("We couldn’t confirm this request. Please try again.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));

    fireEvent.click(screen.getByRole("button", { name: "Confirm removal" }));
    await waitFor(() => expect(onCommit).toHaveBeenCalledTimes(3));
  });

  it("handles pagination errors, Enter/IME search navigation, and unmount aborts", async () => {
    const held = Promise.withResolvers<Response>();
    fetcher.mockReturnValueOnce(held.promise);
    const pendingView = render(
      <RepositoryDirectoryDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={[]}
        mode="draft"
        onCommit={vi.fn()}
      />,
    );
    pendingView.unmount();
    held.resolve(response({ connected: true, items: [], next_cursor: null }));
    await Promise.resolve();
    await Promise.resolve();

    const rejected = Promise.withResolvers<Response>();
    fetcher.mockReturnValueOnce(rejected.promise);
    const failedAbortView = render(
      <RepositoryDirectoryDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={[]}
        mode="draft"
        onCommit={vi.fn()}
      />,
    );
    failedAbortView.unmount();
    rejected.reject(new Error("aborted"));
    await Promise.resolve();
    await Promise.resolve();

    fetcher
      .mockResolvedValueOnce(
        response({
          connected: true,
          items: [{ full_name: "acme/alpha", default_branch: "main", private: false }],
          next_cursor: "p2",
        }),
      )
      .mockRejectedValueOnce(new Error("page2 failed"));

    const pendingCommit = Promise.withResolvers<string | null>();
    const onCommit = vi.fn().mockReturnValueOnce(pendingCommit.promise);
    render(
      <RepositoryDirectoryDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={[]}
        mode="draft"
        onCommit={onCommit}
      />,
    );
    const search = await screen.findByRole("searchbox", { name: "Search GitHub repositories" });
    const box = await screen.findByLabelText("acme/alpha");
    fireEvent.keyDown(search, { key: "a" });
    fireEvent.keyDown(search, { key: "Enter", isComposing: true });
    fireEvent.keyDown(search, { key: "Enter" });
    expect(document.activeElement).toBe(box);
    fireEvent.keyDown(box, { key: "Tab" });

    fireEvent.click(screen.getByRole("button", { name: "Load more repositories" }));
    expect(await screen.findByText("The request could not be confirmed. Retry the same operation.")).toBeTruthy();

    // Duplicate submits while save is in flight are ignored.
    const form = screen.getByRole("dialog").querySelector("form");
    if (!form) throw new Error("Expected form");
    fireEvent.submit(form);
    fireEvent.submit(form);
    expect(onCommit).toHaveBeenCalledTimes(1);
    await act(async () => {
      pendingCommit.resolve(null);
    });
  });
});
