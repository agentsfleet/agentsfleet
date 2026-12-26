import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

const {credential, workspaces, chat, request} = vi.hoisted(() => ({credential: vi.fn(), workspaces: vi.fn(), chat: vi.fn(), request: vi.fn()}));
vi.mock("@/lib/auth/platform", () => ({hasScope: () => Promise.resolve(false)}));
vi.mock("@/lib/auth/credential", () => ({requireCredential: credential}));
vi.mock("@/lib/workspace", () => ({listTenantWorkspacesCached: workspaces}));
vi.mock("@/lib/api/client", () => ({request}));
vi.mock("next/navigation", () => ({notFound: () => { throw new Error("not-found"); }}));
vi.mock("@/components/domain/fleet/NewFleetChatDynamic", () => ({default: chat}));
import Page from "../../app/(dashboard)/w/[workspaceId]/fleets/new/page";

const WORKSPACE = "0199a801-1000-7000-8000-000000000001";

beforeEach(() => {
  vi.resetAllMocks();
  credential.mockResolvedValue("synthetic-session");
  workspaces.mockResolvedValue({items: [{id: WORKSPACE, account: {tenant_id: "account-owner"}}]});
  chat.mockReturnValue(<p>New fleet composer</p>);
});

function page(workspace = WORKSPACE) {
  return Page({params: Promise.resolve({workspaceId: workspace})});
}

describe("New fleet", () => {
  it("authenticates before reading the workspace", async () => {
    credential.mockRejectedValue(new Error("sign-in"));
    await expect(page()).rejects.toThrow("sign-in");
    expect(workspaces).not.toHaveBeenCalled(); expect(request).not.toHaveBeenCalled(); expect(chat).not.toHaveBeenCalled();
  });
  it("renders the composer without loading models or creating a fleet", async () => {
    expect(renderToStaticMarkup(await page())).toContain("New fleet composer");
    expect(chat.mock.calls[0]?.[0]).toEqual({account: "account-owner", workspace: WORKSPACE});
    expect(request).not.toHaveBeenCalled();
    expect(workspaces).toHaveBeenCalledWith("synthetic-session");
  });
  it.each(["foreign", ".."])("hides an unowned workspace %s", async (workspace) => {
    await expect(page(workspace)).rejects.toThrow("not-found");
    expect(chat).not.toHaveBeenCalled();
  });
  it("preserves dependency failure without guessing a workspace", async () => {
    workspaces.mockRejectedValue(new Error("workspace dependency unavailable"));
    await expect(page()).rejects.toThrow("workspace dependency unavailable");
    expect(chat).not.toHaveBeenCalled();
  });
});
