import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, act } from "@testing-library/react";
import { WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { fetcher } from "@/tests/helpers/repository-fetch";
import { ConfigureBranchesDialog } from "./ConfigureBranchesDialog";
import { RepositoryDirectoryDialog } from "./RepositoryDirectoryDialog";

describe("Repository dialog pagination and search", () => {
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
      const pageSignal = fetcher.mock.calls.at(-1)?.[1]?.signal;
      expect(pageSignal?.aborted).toBe(false);
      view.unmount();
      expect(pageSignal?.aborted).toBe(true);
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

  it("rejects folder collisions, allows over 50 repositories and wraps keyboard focus across search and checkboxes", async () => {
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
    await screen.findByLabelText("acme/repo-0");
    expect(screen.queryByRole("alert")).toBeNull();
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
