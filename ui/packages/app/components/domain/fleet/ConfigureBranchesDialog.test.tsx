import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within, act } from "@testing-library/react";
import { WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { fetcher } from "@/tests/helpers/repository-fetch";
import { ConfigureBranchesDialog } from "./ConfigureBranchesDialog";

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
    const branchSignal = fetcher.mock.calls.at(-1)?.[1]?.signal;
    expect(branchSignal?.aborted).toBe(false);
    view.unmount();
    expect(branchSignal?.aborted).toBe(true);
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
});
