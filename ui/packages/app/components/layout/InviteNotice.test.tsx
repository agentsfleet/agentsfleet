import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import type { WaitingInvite } from "@/lib/api/invites";

const { pathname } = vi.hoisted(() => ({ pathname: vi.fn<() => string>() }));
vi.mock("next/navigation", () => ({ usePathname: () => pathname() }));

import { TEAM_PATH, teamInvitationsPath } from "@/app/(dashboard)/settings/members/copy";
import { InviteNotice, inviteNoticeText } from "./InviteNotice";
import { accountLabel } from "./workspace-groups";

const FROM_JOHN: WaitingInvite = { id: "inv_1", account: { tenant_id: "t_john", owner_name: "John" }, expires_at: "1970-01-01T00:00:00.001Z" };
const FROM_MARY: WaitingInvite = { id: "inv_2", account: { tenant_id: "t_mary", owner_name: "Mary" }, expires_at: "1970-01-01T00:00:00.001Z" };
const NOTICE = "invite-notice";

beforeEach(() => pathname.mockReturnValue("/w/ws_1/fleets"));
afterEach(() => cleanup());

describe("InviteNotice", () => {
  it("should render nothing while no invite waits", () => {
    render(<InviteNotice waiting={[]} />);
    expect(screen.queryByTestId(NOTICE)).toBeNull();
  });

  it("names the inviting account and links to the pending list on Team", () => {
    render(<InviteNotice waiting={[FROM_JOHN]} />);
    const notice = screen.getByTestId(NOTICE);
    expect(notice.textContent).toContain(accountLabel("John"));
    expect(screen.getByRole("link", { name: "Review" }).getAttribute("href")).toBe(teamInvitationsPath());
  });

  it("should announce itself as a live status region", () => {
    render(<InviteNotice waiting={[FROM_JOHN]} />);
    expect(screen.getByRole("status").dataset.testid).toBe(NOTICE);
  });

  it("should count several waiting invites instead of naming one", () => {
    expect(inviteNoticeText([FROM_JOHN, FROM_MARY])).toBe("You have 2 invites waiting.");
  });

  it("stays hidden on Team, where the invite is listed", () => {
    pathname.mockReturnValue(TEAM_PATH);
    render(<InviteNotice waiting={[FROM_JOHN]} />);
    expect(screen.queryByTestId(NOTICE)).toBeNull();
  });

  it("should still show on a route that merely starts with the same letters", () => {
    pathname.mockReturnValue(`${TEAM_PATH}-archive`);
    render(<InviteNotice waiting={[FROM_JOHN]} />);
    expect(screen.getByTestId(NOTICE)).toBeTruthy();
  });
});
