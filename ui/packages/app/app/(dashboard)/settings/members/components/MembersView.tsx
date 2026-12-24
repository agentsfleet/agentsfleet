"use client";

import { type TransitionStartFunction, useDeferredValue, useEffect, useRef, useState, useTransition } from "react";
import { Alert, Badge, PageHeader, PageLayout, PageTitle, Section } from "@agentsfleet/design-system";
import { CollectionToolbar } from "@/components/domain/shared/navigation/CollectionToolbar";
import { UsersIcon } from "@phosphor-icons/react/ssr";
import type { InviteSummary, WaitingInvite } from "@/lib/api/invites";
import type { MemberSummary } from "@/lib/api/tenant-members";
import { accountLabel } from "@/components/layout/workspace-groups";
import { presentErrorString } from "@/lib/errors";
import InviteDialogDynamic from "@/components/domain/shared/dialogs/InviteDialogDynamic";
import { acceptInviteAction, loadTeamAction, removeMemberAction, revokeInviteAction, sendInviteEmailAction } from "../actions";
import { MEMBERS_DESCRIPTION, MEMBERS_TITLE, teamInvitationsPath } from "../copy";
import { CONFIRM_KIND, TeamConfirm, memberName, type ConfirmTarget, type ConfirmTargetActive } from "./TeamConfirm";
import { TEAM_CAPTION, TeamTable, type IncomingInvitation } from "./TeamTable";

type Props = {
  initialMembers: MemberSummary[];
  initialInvites: InviteSummary[];
  viewerUserId: string;
  waiting?: WaitingInvite[];
  linkedInvite?: string;
};

// Refresh the affected list on success. Reconcile both on uncertain outcomes.
function useTeamLists({ initialMembers, initialInvites }: Props, startTransition: TransitionStartFunction) {
  const [members, setMembers] = useState(initialMembers);
  const [invites, setInvites] = useState(initialInvites);
  const [error, setError] = useState<string | null>(null);

  function refresh(list?: "members" | "invites", afterReload?: () => void) {
    startTransition(async () => {
      const result = await loadTeamAction(list);
      if (!result.ok) {
        // A refusal set just before this reload says what to do; a failed
        // reload only says the lists may be stale, so it never replaces one.
        const reloadFailed = presentErrorString({ errorCode: result.errorCode, message: result.error, action: "reload this page's lists" });
        setError((current) => current ?? reloadFailed);
        return;
      }
      if (result.data.members) setMembers(result.data.members);
      if (result.data.invites) setInvites(result.data.invites);
      afterReload?.();
    });
  }

  return { members, invites, error, setError, refresh };
}

type TeamLists = ReturnType<typeof useTeamLists>;

// The confirm dialog the table shares and the changes the page makes. Each
// change re-reads the lists, so a row shows what the backend recorded.
// `onRemoved` runs once a removal or revoke has landed and its row is gone.
function useTeamChanges({ setError, refresh }: TeamLists, startTransition: TransitionStartFunction, onRemoved: () => void) {
  const [target, setTarget] = useState<ConfirmTarget>(null);

  // Settles once the request has answered. `ConfirmDialog` holds both of its
  // buttons while the promise it is handed runs, so a second confirm cannot
  // send a second request.
  function confirm(active: ConfirmTargetActive): Promise<void> {
    setError(null);
    const answered = Promise.withResolvers<void>();
    startTransition(async () => {
      try {
        const revoking = active.kind === CONFIRM_KIND.revoke;
        const result = revoking ? await revokeInviteAction(active.invite.id) : await removeMemberAction(active.member.user_id);
        if (!result.ok) {
          const action = revoking ? "revoke the invite" : "remove the member";
          setError(presentErrorString({ errorCode: result.errorCode, message: result.error, action }));
          refresh();
          return;
        }
        setTarget(null);
        refresh(revoking ? "invites" : "members", onRemoved);
      } finally {
        answered.resolve();
      }
    });
    return answered.promise;
  }

  function resend(invite: InviteSummary) {
    setError(null);
    startTransition(async () => {
      const result = await sendInviteEmailAction(invite.id);
      if (!result.ok) {
        setError(presentErrorString({ errorCode: result.errorCode, message: result.error, action: "send the invite email" }));
      }
      refresh(result.ok ? "invites" : undefined);
    });
  }

  function dismiss() {
    setTarget(null);
    setError(null);
  }

  return { target, setTarget, confirm, resend, dismiss };
}

// One transition for the lists and the changes, so a control stays held until
// the reload behind its change has landed too.
function useTeam(props: Props, onRemoved: () => void) {
  const [pending, startTransition] = useTransition();
  const lists = useTeamLists(props, startTransition);
  const changes = useTeamChanges(lists, startTransition, onRemoved);
  return { ...lists, ...changes, pending };
}

// The row whose button opened the dialog is gone after a removal, and focus
// would fall to the page with it; it lands on the team's table instead.
function useFocusAfterRemoval() {
  const regionRef = useRef<HTMLDivElement>(null);
  const [removals, setRemovals] = useState(0);
  useEffect(() => {
    if (removals > 0) regionRef.current?.focus();
  }, [removals]);
  return { regionRef, onRemoved: () => setRemovals((count) => count + 1) };
}

function useIncomingInvitations(waiting: Props["waiting"], linkedInvite: Props["linkedInvite"]) {
  const [accepted, setAccepted] = useState<string[]>([]);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const [accepting, setAccepting] = useState<string | null>(null);
  const request = useRef(false);
  const noticeRef = useRef<HTMLOutputElement>(null);
  useEffect(() => {if (message) noticeRef.current?.focus();}, [message]);
  const incoming: IncomingInvitation[] = (waiting ?? []).filter(invite => !accepted.includes(invite.id))
    .map(invite => ({id: invite.id, account: accountLabel(invite.account.owner_name), expiresAt: invite.expires_at}));
  if (linkedInvite && !accepted.includes(linkedInvite)) {
    const index = incoming.findIndex(invite => invite.id === linkedInvite);
    if (index < 0) incoming.unshift({id: linkedInvite, account: "Invitation link"});
    else if (index > 0) incoming.unshift(...incoming.splice(index, 1));
  }

  async function accept(invite: IncomingInvitation) {
    if (request.current) return;
    request.current = true;
    setAccepting(invite.id);
    setMessage("");
    setError("");
    try {
      const result = await acceptInviteAction(invite.id);
      if (!result.ok) {
        setError(presentErrorString({errorCode: result.errorCode, message: result.error, action: "accept the invite"}));
        return;
      }
      setAccepted(ids => [...ids, invite.id]);
      if (linkedInvite === invite.id) window.history.replaceState(null, "", teamInvitationsPath());
      const count = result.data.workspace_ids.length;
      setMessage(count ? `Invitation accepted. ${count} ${count === 1 ? "workspace is" : "workspaces are"} available in the workspace switcher.` : "Invitation accepted.");
    } catch {
      setError("Couldn’t confirm acceptance. Try again.");
    } finally {
      setAccepting(null);
      request.current = false;
    }
  }

  return {incoming, accepting, accept, notice: error ? <Alert variant="destructive">{error}</Alert> :
    message ? <output ref={noticeRef} tabIndex={-1} className="block text-label text-success">{message}</output> : null};
}

export function MembersView(props: Props) {
  const { regionRef, onRemoved } = useFocusAfterRemoval();
  const team = useTeam(props, onRemoved);
  const [search, setSearch] = useState("");
  const query = useDeferredValue(search.trim().toLowerCase());
  const members = team.members.filter(member => `${memberName(member)} ${member.email}`.toLowerCase().includes(query));
  const invites = team.invites.filter(invite => invite.email.toLowerCase().includes(query));
  const received = useIncomingInvitations(props.waiting, props.linkedInvite);
  const ownerName = team.members.find(member => member.user_id === props.viewerUserId && member.role === "owner")?.display_name;
  return (
    <PageLayout className="gap-2xl">
      <PageHeader className="max-summary:gap-xl summary-medium:items-center" description={MEMBERS_DESCRIPTION} actions={<InviteDialogDynamic ownerName={ownerName} onSettled={() => team.refresh("invites")} />}>
        <PageTitle>{MEMBERS_TITLE}</PageTitle>
      </PageHeader>
      {/* Reachable by script only, for the focus a removal hands back. A screen
          reader announces it by its label; no outline marks it for a mouse. */}
      <Section ref={regionRef} tabIndex={-1} aria-label={TEAM_CAPTION} className="gap-2xl focus:outline-none">
        <div className="flex flex-wrap items-start gap-lg border-b border-border pb-2xl summary:items-center summary:gap-xl summary:pt-5">
          <UsersIcon size={24} className="shrink-0 text-muted-foreground" aria-hidden="true" />
          <div className="min-w-0 flex-1 space-y-sm"><p className="text-label font-semibold">{ownerName ? `${ownerName}’s account` : "Your account"}</p><p className="text-label text-muted-foreground">Members can open every workspace in this account.</p></div><div className="basis-full pl-9 summary:basis-auto summary:pl-0"><Badge>You’re the owner</Badge></div>
        </div>
        <CollectionToolbar label="Search name or email" value={search} onChange={setSearch} summary="Account-wide access" />
        <TeamTable
          viewerUserId={props.viewerUserId}
          memberCount={team.members.length}
          inviteCount={team.invites.length + received.incoming.length}
          searching={query !== ""}
          members={members}
          invites={invites}
          pending={team.pending}
          incoming={received.incoming.filter(invite => invite.account.toLowerCase().includes(query))}
          accepting={received.accepting}
          onAccept={invite => void received.accept(invite)}
          acceptance={received.notice}
          onRemove={(member) => team.setTarget({ kind: CONFIRM_KIND.remove, member })}
          onRevoke={(invite) => team.setTarget({ kind: CONFIRM_KIND.revoke, invite })}
          onResend={team.resend}
        />
      </Section>
      <p className="text-eyebrow leading-eyebrow text-text-dim">Members share access to this account’s workspaces. Removing someone ends that access.</p>
      {team.error && team.target === null ? <Alert variant="destructive">{team.error}</Alert> : null}
      <TeamConfirm target={team.target} error={team.error} onOpenChange={team.dismiss} onConfirm={team.confirm} />
    </PageLayout>
  );
}
