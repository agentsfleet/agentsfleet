// The Members page's header, shared by the page and its loading state. A plain
// module rather than the client view, because a server component importing a
// value from a "use client" file receives a reference, not the string.
export const MEMBERS_TITLE = "Team";
export const MEMBERS_DESCRIPTION = "Invite people and manage access to your account’s workspaces.";
export const TEAM_PATH = "/settings/members";
export const PENDING_INVITATIONS_ID = "pending-invitations";

export function teamInvitationsPath(inviteId?: string): string {
  const selection = inviteId ? `?invite=${encodeURIComponent(inviteId)}` : "";
  return `${TEAM_PATH}${selection}#${PENDING_INVITATIONS_ID}`;
}
