"use client";

import type { ReactNode } from "react";
import { Button, CopyButton, DashboardPanel, DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger, Section, SectionHeader, Time } from "@agentsfleet/design-system";
import { DotsThreeIcon, EnvelopeSimpleIcon, PaperPlaneTiltIcon, TrashIcon } from "@phosphor-icons/react/ssr";
import type { InviteSummary } from "@/lib/api/invites";
import { EMAIL_STATUS } from "@/lib/api/invites-types";
import type { MemberSummary } from "@/lib/api/tenant-members";
import { ACCOUNT_ROLE } from "@/lib/api/workspaces-types";
import { nameInitials } from "@/lib/auth/account-name";
import { PENDING_INVITATIONS_ID } from "../copy";
import { memberName } from "./TeamConfirm";

export type IncomingInvitation = {id: string; account: string; expiresAt?: string};

type Props = {
  viewerUserId: string;
  memberCount: number; inviteCount: number; searching: boolean;
  members: MemberSummary[]; invites: InviteSummary[]; pending: boolean;
  onRemove: (member: MemberSummary) => void;
  onRevoke: (invite: InviteSummary) => void;
  onResend: (invite: InviteSummary) => void;
  incoming: IncomingInvitation[]; accepting: string | null;
  onAccept: (invite: IncomingInvitation) => void;
  acceptance: ReactNode;
};

export const TEAM_CAPTION = "People";
const ROSTER_ROW = "grid min-w-0 grid-cols-[minmax(0,1fr)_44px] items-center gap-md p-xl " +
  "summary:grid-cols-[36px_minmax(0,1fr)_72px_36px] summary:gap-x-lg summary:gap-y-1.5 summary:px-5 summary:py-4.5 " +
  "summary:min-[901px]:grid-cols-[36px_minmax(0,1fr)_76px_148px_36px] summary:min-[901px]:gap-x-xl summary:min-[901px]:gap-y-sm";
const ROSTER_AVATAR = "col-start-1 row-start-1 hidden size-9 shrink-0 items-center justify-center rounded-full text-eyebrow font-bold summary:flex";
const ROSTER_IDENTITY = "col-start-1 row-start-1 min-w-0 summary:col-start-2";
const ROSTER_ROLE = "col-start-1 row-start-2 text-label text-muted-foreground summary:col-start-3 summary:row-start-1";
const ROSTER_DATE = "col-start-1 row-start-3 text-eyebrow leading-eyebrow text-text-dim " +
  "summary:col-start-2 summary:row-start-2 summary:min-[901px]:col-start-4 summary:min-[901px]:row-start-1";
const ROSTER_ACTION = "col-start-2 row-start-1 summary:col-start-4 summary:min-[901px]:col-start-5";

export function TeamTable({members, invites, memberCount, inviteCount, searching, pending, viewerUserId, onRemove, onRevoke, onResend,
  incoming, accepting, onAccept, acceptance}: Props) {
  const invitations = [
    ...incoming.map(invite => <IncomingInvitationRow key={invite.id} invite={invite} pending={pending} accepting={accepting} onAccept={onAccept} />),
    ...invites.map(invite => <InvitationRow key={invite.id} invite={invite} pending={pending} onResend={onResend} onRevoke={onRevoke} />),
  ];
  return <div className="space-y-2xl" aria-busy={pending}>
    <RosterSection title="Members" count={memberCount} empty={searching ? "No members match your search." : "No members."}>
      {members.map(member => <MemberRow key={member.user_id} member={member} pending={pending} viewerUserId={viewerUserId} onRemove={onRemove} />)}
    </RosterSection>
    <RosterSection id={PENDING_INVITATIONS_ID} title="Pending invitations" count={inviteCount} notice={acceptance}
      empty={searching ? "No invitations match your search." : "No pending invitations."}>
      {invitations}
    </RosterSection>
  </div>;
}

function RosterSection({id, title, count, empty, notice, children}: {id?: string; title: string; count: number; empty: string; notice?: ReactNode; children: ReactNode[]}) {
  return <Section id={id} aria-label={title} className="block space-y-md">
    <SectionHeader count={count}>{title}</SectionHeader>
    {notice}
    <DashboardPanel padding="none">
      {children.length ? <ul className="divide-y divide-border">{children}</ul> :
        <p className="p-2xl text-label text-muted-foreground">{empty}</p>}
    </DashboardPanel>
  </Section>;
}

function IncomingInvitationRow({invite, pending, accepting, onAccept}: Pick<Props, "pending" | "accepting" | "onAccept"> & {invite: IncomingInvitation}) {
  const active = invite.id === accepting;
  return <li aria-label={invite.account} className="grid min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-lg p-xl summary:grid-cols-[36px_minmax(0,1fr)_auto] summary:px-5 summary:py-4.5">
    <span className={`${ROSTER_AVATAR} border border-border text-muted-foreground`} aria-hidden="true"><EnvelopeSimpleIcon size={18} /></span>
    <div className={ROSTER_IDENTITY}>
      <p className="wrap-anywhere text-label font-semibold">{invite.account}</p>
      <p className="mt-sm text-label text-muted-foreground">Join as a member with access to this account’s workspaces.</p>
      {invite.expiresAt ? <p className="mt-xs text-eyebrow text-muted-foreground">Expires <Time value={invite.expiresAt} format="date" tooltip /></p> : null}
    </div>
    <Button type="button" size="sm" className="min-h-11 justify-self-end summary:min-h-9"
      disabled={pending || accepting !== null} aria-busy={active} onClick={() => onAccept(invite)}>{active ? "Accepting…" : "Accept"}</Button>
  </li>;
}

function MemberRow({member, pending, onRemove, viewerUserId}: Pick<Props, "pending" | "onRemove" | "viewerUserId"> & {member: MemberSummary}) {
  const owner = member.role === ACCOUNT_ROLE.owner;
  const self = member.user_id === viewerUserId;
  const name = memberName(member);
  const initials = nameInitials(name);
  return <li aria-label={name} className={ROSTER_ROW}>
    <span className={`${ROSTER_AVATAR} ${self ? "bg-muted" : "bg-pulse/15 text-success"}`} aria-hidden="true">{initials}</span>
    <div className={ROSTER_IDENTITY}><p className="break-words text-label font-semibold"><span>{name}</span>{self ? <span className="ml-md text-eyebrow font-normal leading-eyebrow text-text-dim">You</span> : null}</p>
      {name !== member.email ? <p className="mt-sm break-all text-label text-muted-foreground">{member.email}</p> : null}</div>
    <span className={`${ROSTER_ROLE} capitalize`}>{member.role}</span>
    <span className={ROSTER_DATE}>Joined <Time value={member.joined_at} format="date" tooltip /></span>
    {!owner ? <div className={ROSTER_ACTION}><DropdownMenu>
      <DropdownMenuTrigger asChild><Button variant="ghost" size="icon-row" className="text-foreground max-summary:size-11" disabled={pending} aria-label={`Manage ${name}`}><DotsThreeIcon aria-hidden="true" /></Button></DropdownMenuTrigger>
      <DropdownMenuContent align="end"><DropdownMenuItem onSelect={() => onRemove(member)}>Remove {name}</DropdownMenuItem></DropdownMenuContent>
    </DropdownMenu></div> : null}
  </li>;
}

function InvitationRow({invite, pending, onResend, onRevoke}: Pick<Props, "pending" | "onResend" | "onRevoke"> & {invite: InviteSummary}) {
  const delivered = invite.email_status === EMAIL_STATUS.sent;
  const status = delivered ? "Invitation sent" : invite.email_status === EMAIL_STATUS.failed ? "Email not sent · Share the invite link" : "Email not set up · Share the invite link";
  return <li aria-label={invite.email} className={ROSTER_ROW}>
    <span className={`${ROSTER_AVATAR} border border-border bg-transparent text-muted-foreground`} aria-hidden="true"><EnvelopeSimpleIcon size={18} /></span>
    <div className={ROSTER_IDENTITY}><p className="break-all text-label font-semibold">{invite.email}</p>
      <p className={`mt-sm text-label ${delivered ? "text-muted-foreground" : "text-warning"}`}>{status}</p></div>
    <span className={ROSTER_ROLE}>Member</span>
    <span className={ROSTER_DATE}>Expires <Time value={invite.expires_at} format="date" tooltip /></span>
    <div className={ROSTER_ACTION}><DropdownMenu>
      <DropdownMenuTrigger asChild><Button variant="ghost" size="icon-row" className="text-foreground max-summary:size-11" disabled={pending} aria-label={`Manage invite for ${invite.email}`}><DotsThreeIcon aria-hidden="true" /></Button></DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {invite.email_status !== EMAIL_STATUS.unconfigured ? <DropdownMenuItem onSelect={() => onResend(invite)}><PaperPlaneTiltIcon aria-hidden="true" />Send invite again</DropdownMenuItem> : null}
        <DropdownMenuItem asChild onSelect={event => event.preventDefault()}><CopyButton value={invite.link} label={`Copy invite link for ${invite.email}`} showLabel className="w-full justify-start border-0 bg-transparent" /></DropdownMenuItem>
        <DropdownMenuItem className="text-destructive focus:text-destructive" onSelect={() => onRevoke(invite)}><TrashIcon aria-hidden="true" />Revoke invite</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu></div>
  </li>;
}
