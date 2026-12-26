import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within, act } from "@testing-library/react";
import { WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { ConfigureBranchesDialog } from "./ConfigureBranchesDialog";
import { RepositoryDirectoryDialog } from "./RepositoryDirectoryDialog";

const fetcher = vi.fn<typeof fetch>();

beforeEach(() => {
  fetcher.mockReset();
  vi.stubGlobal("fetch", fetcher);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("RepositoryDirectoryDialog", () => {
  it("requires a fresh review if a checkout arrives while confirming removal", async () => {
    fetcher.mockResolvedValueOnce(response({connected: true, next_cursor: null, items: []}));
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
    fireEvent.submit(screen.getByLabelText("org/app").closest("form")!);
    expect(commit).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", {name: "Review saved repositories"}));
    fireEvent.click(screen.getByRole("button", {name: "Done"}));
    await waitFor(() => expect(commit).toHaveBeenCalledWith(updated));
  });

  it("counts other providers toward the 50 checkouts and lets the user undo an excess selection", async () => {
    const otherRepositories = Array.from({length: 49}, (_, index) => `team/repo-${index}`);
    fetcher.mockResolvedValueOnce(response({connected: true, next_cursor: null,
      items: ["alpha", "beta"].map(name => ({full_name: "org/" + name, default_branch: "main", private: false}))}));
    const commit = vi.fn();
    render(<RepositoryDirectoryDialog open onOpenChange={vi.fn()} workspace={WORKSPACE}
      selected={[]} otherRepositories={otherRepositories} mode="existing" onCommit={commit} />);
    fireEvent.click(await screen.findByLabelText("org/alpha"));
    const done = screen.getByRole("button", {name: "Done"});
    expect(done.hasAttribute("disabled")).toBe(false);
    fireEvent.click(screen.getByLabelText("org/beta"));
    expect(screen.getByRole("alert").textContent).toContain("50 repositories");
    expect(done.hasAttribute("disabled")).toBe(true);
    fireEvent.click(screen.getByLabelText("org/beta"));
    fireEvent.click(done);
    await waitFor(() => expect(commit).toHaveBeenCalledWith([{provider: "github", repository: "org/alpha", base_branch: null}]));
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
    expect(onStatus).toHaveBeenCalledWith(true);

    // Load page 2.
    fireEvent.click(screen.getByRole("button", { name: "Load more repositories" }));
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

  it("shows disconnected GitHub CTA, retryable fetch failures, and empty installation copy", async () => {
    fetcher
      .mockResolvedValueOnce(response({ connected: false, items: [], next_cursor: null }))
      .mockResolvedValueOnce(response({ user_message: "GitHub temporarily unavailable" }, 503))
      .mockResolvedValueOnce(response({ connected: true, items: [], next_cursor: null }));

    const view = render(
      <RepositoryDirectoryDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={[]}
        mode="draft"
        onCommit={vi.fn()}
      />,
    );
    expect(await screen.findByText("Connect GitHub to choose repositories.")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Open Apps & tools" }).getAttribute("href")).toBe(`/settings/apps?workspace_id=${WORKSPACE}#app-github`);

    view.rerender(
      <RepositoryDirectoryDialog
        open={false}
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={[]}
        mode="draft"
        onCommit={vi.fn()}
      />,
    );
    view.rerender(
      <RepositoryDirectoryDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={[]}
        mode="draft"
        onCommit={vi.fn()}
      />,
    );
    expect(await screen.findByText("GitHub temporarily unavailable")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("No repositories available for this GitHub installation.")).toBeTruthy();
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
    fireEvent.keyDown(search, { key: "a" });
    fireEvent.keyDown(search, { key: "Enter", isComposing: true });
    fireEvent.keyDown(search, { key: "Enter" });
    const box = screen.getByLabelText("acme/alpha");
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

describe("ConfigureBranchesDialog", () => {
  it("never requests branches for a closed dialog", () => {
    render(<ConfigureBranchesDialog open={false} workspace={WORKSPACE} onOpenChange={vi.fn()}
      repositories={[{provider: "github", repository: "org/app", base_branch: "main"}]} onCommit={vi.fn()} />);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(fetcher).not.toHaveBeenCalled();
  });

  it("loads branches, supports Repo default, existing branches, validated custom branch entry, and server refusal", async () => {
    fetcher
      .mockResolvedValueOnce(response({ items: [{ name: "main" }, { name: "develop" }], default_branch: "main", next_cursor: null }))
      .mockRejectedValueOnce(new Error("branch read offline"));
    const onCommit = vi
      .fn()
      .mockResolvedValueOnce("Branch rejected by server")
      .mockRejectedValueOnce(new Error("save boom"))
      .mockResolvedValueOnce(null);
    const onOpenChange = vi.fn();

    render(
      <ConfigureBranchesDialog
        open
        onOpenChange={onOpenChange}
        workspace={WORKSPACE}
        repositories={[
          { provider: "github", repository: "acme/alpha", base_branch: "release/v1" },
          { provider: "github", repository: "acme/beta", base_branch: null },
          { provider: "github", repository: "bare-repo", base_branch: null },
        ]}
        onCommit={onCommit}
      />,
    );

    // Wait for branch fetch to settle (bare-repo is skipped because splitRepository returns null).
    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));

    const match = window.matchMedia.bind(window);
    const compact = match("(max-height: 32rem)");
    Object.defineProperty(compact, "matches", {value: true});
    vi.spyOn(window, "matchMedia").mockImplementation(query => query.includes("max-height") ? compact : match(query));
    // Open dropdown for acme/alpha and select an existing branch first, then Other branch…
    const triggerAlpha = screen.getByRole("combobox", { name: "Base branch for acme/alpha" });
    fireEvent.click(triggerAlpha);
    fireEvent.click(await screen.findByRole("option", { name: "develop" }));
    fireEvent.click(triggerAlpha);
    fireEvent.click(await screen.findByRole("option", { name: "Other branch…" }));

    const customInput = await screen.findByLabelText("Custom branch for acme/alpha");
    await new Promise<void>((resolve) => {
      requestAnimationFrame(() => resolve());
    });
    fireEvent.change(customInput, { target: { value: "bad..branch" } });
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.getByRole("alert").textContent).toContain("Enter a Git branch name");
    expect(onCommit).not.toHaveBeenCalled();

    fireEvent.change(customInput, { target: { value: "" } });
    fireEvent.change(customInput, { target: { value: "feat/custom-base" } });

    // Open dropdown for acme/beta, select Other branch… (empty custom label), then switch back to Repo default.
    const triggerBeta = screen.getByRole("combobox", { name: "Base branch for acme/beta" });
    fireEvent.click(triggerBeta);
    fireEvent.click(await screen.findByRole("option", { name: "Other branch…" }));
    await new Promise<void>((resolve) => {
      requestAnimationFrame(() => resolve());
    });
    fireEvent.click(triggerBeta);
    const menu = await screen.findByRole("listbox");
    fireEvent.click(within(menu).getByRole("option", { name: "Repo default" }));

    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(await screen.findByText("Branch rejected by server")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(await screen.findByText("We couldn’t confirm this request. Please try again.")).toBeTruthy();

    const pendingSave = Promise.withResolvers<string | null>();
    onCommit.mockReturnValueOnce(pendingSave.promise);
    const form = screen.getByRole("dialog").querySelector("form");
    if (!form) throw new Error("Expected form");
    fireEvent.submit(form);
    fireEvent.submit(form);
    expect(onCommit).toHaveBeenCalledTimes(3);
    await act(async () => {
      pendingSave.resolve(null);
    });
    await waitFor(() =>
      expect(onCommit).toHaveBeenLastCalledWith([
        { provider: "github", repository: "acme/alpha", base_branch: "feat/custom-base" },
        { provider: "github", repository: "acme/beta", base_branch: null },
        { provider: "github", repository: "bare-repo", base_branch: null },
      ]),
    );
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("aborts in-flight branch reads when unmounted", async () => {
    const held = Promise.withResolvers<Response>();
    fetcher.mockReturnValueOnce(held.promise);
    const view = render(
      <ConfigureBranchesDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        repositories={[{ provider: "github", repository: "acme/alpha", base_branch: null }]}
        onCommit={vi.fn()}
      />,
    );
    view.unmount();
    held.resolve(response({ items: [{ name: "main" }], default_branch: "main", next_cursor: null }));
    await Promise.resolve();
    await Promise.resolve();

    const emptyView = render(
      <ConfigureBranchesDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        repositories={[]}
        onCommit={vi.fn()}
      />,
    );
    expect(screen.getByRole("button", { name: "Done" })).toBeTruthy();
    emptyView.unmount();
  });

  it("aborts in-flight loadMore requests cleanly on unmount for both resolve and reject", async () => {
    for (const rejectOnAbort of [false, true]) {
      const held = Promise.withResolvers<Response>();
      fetcher
        .mockResolvedValueOnce(
          response({
            connected: true,
            items: [{ full_name: "acme/alpha", default_branch: "main", private: true }],
            next_cursor: "1",
          }),
        )
        .mockReturnValueOnce(held.promise);
      const view = render(
        <RepositoryDirectoryDialog
          open
          onOpenChange={vi.fn()}
          workspace={WORKSPACE}
          selected={[]}
          mode="draft"
          onCommit={vi.fn()}
        />,
      );
      const more = await screen.findByRole("button", { name: "Load more repositories" });
      fireEvent.click(more);
      view.unmount();
      if (rejectOnAbort) {
        held.reject(new DOMException("Aborted", "AbortError"));
      } else {
        held.resolve(response({ connected: true, items: [], next_cursor: null }));
      }
      await Promise.resolve();
      await Promise.resolve();
    }
  });

  it("queries the server with debounced ?q= when more pages exist, surfaces errors, and aborts cleanly", async () => {
    vi.useFakeTimers();
    try {
      const abortedResolve = Promise.withResolvers<Response>();
      const abortedReject = Promise.withResolvers<Response>();
      fetcher
        .mockResolvedValueOnce(
          response({
            connected: true,
            items: [{ full_name: "acme/alpha", default_branch: "main", private: false }],
            next_cursor: "100",
          }),
        )
        .mockResolvedValueOnce(
          response({
            connected: true,
            items: [{ full_name: "acme/zeta", default_branch: "main", private: false }],
            next_cursor: null,
          }),
        )
        .mockResolvedValueOnce(
          response({
            connected: true,
            items: [],
            next_cursor: null,
          }),
        )
        .mockRejectedValueOnce(new Error("search offline"))
        .mockReturnValueOnce(abortedResolve.promise)
        .mockReturnValueOnce(abortedReject.promise);

      const view = render(
        <RepositoryDirectoryDialog
          open
          onOpenChange={vi.fn()}
          workspace={WORKSPACE}
          selected={[]}
          mode="draft"
          onCommit={vi.fn()}
        />,
      );
      await act(async () => {
        await Promise.resolve();
        await Promise.resolve();
      });
      const search = screen.getByRole("searchbox", { name: "Search GitHub repositories" });
      fireEvent.change(search, { target: { value: "zeta" } });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(200);
      });
      expect(screen.getByLabelText("acme/zeta")).toBeTruthy();
      expect(fetcher.mock.calls[1]?.[0]).toEqual(expect.stringContaining("q=zeta"));

      // Empty server search results show No matching repositories and keep Done available.
      fireEvent.change(search, { target: { value: "nomatch" } });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(200);
      });
      expect(screen.getByRole("status").textContent).toContain("No matching repositories.");
      expect(screen.getByRole("button", { name: "Done" })).toBeTruthy();

      // Server search failure surfaces error.
      fireEvent.change(search, { target: { value: "fail" } });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(200);
      });
      expect(screen.getByRole("alert").textContent).toContain("could not be confirmed");

      // Aborted in-flight search resolving late ignores stale response.
      fireEvent.change(search, { target: { value: "slow1" } });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(200);
      });
      fireEvent.change(search, { target: { value: "slow2" } });
      abortedResolve.resolve(response({ connected: true, items: [], next_cursor: null }));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(200);
      });
      view.unmount();
      abortedReject.reject(new DOMException("Aborted", "AbortError"));
      await act(async () => {
        await Promise.resolve();
        await Promise.resolve();
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it("enforces folder collision and 50-repo limits and wraps keyboard focus across search and checkboxes", async () => {
    const fiftyOne = Array.from({ length: 51 }, (_, i) => ({
      full_name: `acme/repo-${i}`,
      default_branch: "main",
      private: false,
    }));
    fetcher.mockResolvedValueOnce(
      response({
        connected: true,
        items: [
          { full_name: "acme/app", default_branch: "main", private: false },
          { full_name: "beta/app", default_branch: "main", private: false },
        ],
        next_cursor: null,
      }),
    );
    const view = render(
      <RepositoryDirectoryDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={[{ provider: "github", repository: "acme/app", base_branch: null }]}
        mode="draft"
        onCommit={vi.fn()}
      />,
    );
    const search = await screen.findByRole("searchbox", { name: "Search GitHub repositories" });
    const boxA = await screen.findByLabelText("acme/app");
    const boxB = await screen.findByLabelText("beta/app");
    fireEvent.keyDown(search, { key: "ArrowUp" });
    expect(document.activeElement).toBe(boxB);
    fireEvent.keyDown(boxB, { key: "ArrowDown" });
    expect(document.activeElement).toBe(search);
    fireEvent.keyDown(search, { key: "ArrowDown" });
    expect(document.activeElement).toBe(boxA);
    fireEvent.keyDown(boxA, { key: "ArrowUp" });
    expect(document.activeElement).toBe(search);
    fireEvent.keyDown(boxA, { key: "ArrowDown" });
    expect(document.activeElement).toBe(boxB);

    fireEvent.click(boxB);
    expect(screen.getByRole("alert").textContent).toContain("Two repositories use the folder");
    view.unmount();

    fetcher.mockResolvedValueOnce(response({ connected: true, items: fiftyOne, next_cursor: null }));
    render(
      <RepositoryDirectoryDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={fiftyOne.map((item) => ({ provider: "github", repository: item.full_name, base_branch: null }))}
        mode="draft"
        onCommit={vi.fn()}
      />,
    );
    expect((await screen.findByRole("alert")).textContent).toContain("Choose up to 50 repositories");
  });

  it("uses item-aligned branch select on short viewports and covers paginated search/loadMore", async () => {
    const originalMatchMedia = window.matchMedia;
    window.matchMedia = vi.fn().mockReturnValue({ matches: true }) as typeof window.matchMedia;
    try {
      fetcher.mockResolvedValueOnce(response({ items: [{ name: "main" }], default_branch: "main", next_cursor: null }));
      const branchView = render(
        <ConfigureBranchesDialog
          open
          onOpenChange={vi.fn()}
          workspace={WORKSPACE}
          repositories={[{ provider: "github", repository: "acme/alpha", base_branch: null }]}
          onCommit={vi.fn()}
        />,
      );
      await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(1));
      fireEvent.click(screen.getByRole("combobox", { name: "Base branch for acme/alpha" }));
      fireEvent.click(await screen.findByRole("option", { name: "Other branch…" }));
      expect(await screen.findByLabelText("Custom branch for acme/alpha")).toBeTruthy();
      branchView.unmount();
    } finally {
      window.matchMedia = originalMatchMedia;
    }

    // Paginated server search + selecting a search pick + loadMore while searching + empty Enter + abort.
    const pendingSearch = Promise.withResolvers<Response>();
    const pendingLoadMore = Promise.withResolvers<Response>();
    fetcher
      .mockResolvedValueOnce(response({ connected: true, items: [{ full_name: "acme/one", default_branch: "main", private: false }], next_cursor: "p2" }))
      .mockResolvedValueOnce(response({ connected: true, items: [{ full_name: "acme/zebra", default_branch: "main", private: false }], next_cursor: "s2" }))
      .mockResolvedValueOnce(response({ connected: true, items: [{ full_name: "acme/zebra-2", default_branch: "main", private: false }], next_cursor: "s3" }))
      .mockReturnValueOnce(pendingLoadMore.promise)
      .mockReturnValueOnce(pendingSearch.promise);

    const view = render(
      <RepositoryDirectoryDialog
        open
        onOpenChange={vi.fn()}
        workspace={WORKSPACE}
        selected={[]}
        mode="draft"
        onCommit={vi.fn()}
      />,
    );
    const search = await screen.findByRole("searchbox", { name: "Search GitHub repositories" });
    await screen.findByLabelText("acme/one");

    fireEvent.change(search, { target: { value: "zebra" } });
    const zebra = await screen.findByLabelText("acme/zebra");
    fireEvent.keyDown(zebra, { key: "Tab" });
    fireEvent.click(zebra);
    fireEvent.click(zebra);
    fireEvent.click(screen.getByRole("button", { name: "Load more repositories" }));
    await screen.findByLabelText("acme/zebra-2");

    // Start loadMore and an in-flight debounced search, then unmount and flush both resolved promises so aborted branches execute.
    fireEvent.click(screen.getByRole("button", { name: "Load more repositories" }));
    fireEvent.change(search, { target: { value: "nomatch-xyz" } });
    fireEvent.keyDown(search, { key: "Enter" });
    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(5));
    view.unmount();
    pendingLoadMore.resolve(response({ connected: true, items: [], next_cursor: null }));
    pendingSearch.resolve(response({ connected: true, items: [], next_cursor: null }));
    await new Promise((resolve) => setTimeout(resolve, 10));
  });
});
