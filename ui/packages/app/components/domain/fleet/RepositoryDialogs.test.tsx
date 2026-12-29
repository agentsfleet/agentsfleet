import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, act } from "@testing-library/react";
import { WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import * as fleetClient from "@/lib/api/fleet-client";
import { fetcher } from "@/tests/helpers/repository-fetch";
import { RepositoryDirectoryDialog } from "./RepositoryDirectoryDialog";

describe("Repository dialog pagination and search", () => {
  it("ignores the old workspace connection when the directory resolves after cancellation", async () => {
    const first = Promise.withResolvers<fleetClient.GithubRepositoriesPage>();
    const read = vi.spyOn(fleetClient, "listGithubRepositories").mockReturnValueOnce(first.promise)
      .mockResolvedValueOnce({connected: true, next_cursor: null,
        items: [{full_name: "team/current", default_branch: "main", private: true}]});
    const status = vi.fn();
    const dialog = (workspace: string) => <RepositoryDirectoryDialog open workspace={workspace} onOpenChange={vi.fn()}
      mode="draft" selected={[]} onCommit={vi.fn()} onConnectionStatus={status} />;
    const view = render(dialog(WORKSPACE));
    const signal = read.mock.calls[0]?.[2];
    view.rerender(dialog("0199a801-1000-7000-8000-000000000099"));
    expect(signal?.aborted).toBe(true);
    await screen.findByLabelText("team/current");
    await act(async () => first.resolve({connected: false, next_cursor: null, items: []}));
    expect(status.mock.calls).toEqual([[true]]);
    expect(screen.getByLabelText("team/current")).toBeTruthy();
  });

  it("retains the saved selection and branch through a failed read and retry in the editor", async () => {
    const selected = [{provider: "github" as const, repository: "team/saved", base_branch: "release"}];
    const commit = vi.fn();
    fetcher.mockResolvedValueOnce(response({user_message: "Directory unavailable"}, 503))
      .mockResolvedValueOnce(response({connected: true, next_cursor: null,
        items: [{full_name: "team/new", default_branch: "main", private: true}]}));
    render(<RepositoryDirectoryDialog open workspace={WORKSPACE} onOpenChange={vi.fn()}
      mode="existing" selected={selected} onCommit={commit} />);
    await screen.findByText("Directory unavailable");
    expect(screen.getByLabelText("team/saved").getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("button", {name: "Try again"}));
    fireEvent.click(await screen.findByLabelText("team/new"));
    fireEvent.click(screen.getByRole("button", {name: "Done"}));
    expect(commit).toHaveBeenCalledWith([...selected, {provider: "github", repository: "team/new", base_branch: null}]);
    expect(fetcher).toHaveBeenCalledTimes(2);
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
});
