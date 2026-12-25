"use client";

import { useContext, type ReactNode } from "react";
import type { ActivityElementData, FleetChatElementData } from "./fleet-chat-elements";
import { Button } from "@agentsfleet/design-system";
import { CheckCircleIcon, GitPullRequestIcon } from "@phosphor-icons/react/ssr";
import { SENDER, senderLabelFor } from "@/lib/turns/turn-summary";
import { FleetActivityRow, useSenderLabel } from "./FleetMessageRow";
import { FleetMarkdown } from "../../shared/chat/FleetMarkdown";
import { FleetPayloadDisclosure } from "./FleetPayloadDisclosure";
import { FleetRunDetails } from "../../conversation/chrome/FleetRunDetails";
import { HasCurrentRequest } from "../../approvals/FleetQuestionPresentation";

export function IntegrationActivityElement({data}: {data: ActivityElementData}) {
  return <ActivityRow data={data} annotation={data.source ? <SourceLink source={data.source} /> : null} />;
}

export function WakeupActivityElement({data}: {data: ActivityElementData}) {
  return <ActivityRow data={data} wokeOnSchedule annotation={<FleetRunDetails turnId={data.turnId} status={data.status} />} />;
}

/** The current gate can differ from the one that produced this historical receipt. */
export function ApprovalActivityElement({data}: {data: ActivityElementData}) {
  const hasRequest = useContext(HasCurrentRequest);
  return <ActivityRow data={data} annotation={hasRequest ? <ActivityLink>
    <a href="#fleet-approvals"><CheckCircleIcon aria-hidden="true" />View current request</a>
  </ActivityLink> : null} />;
}

export function DefaultActivityElement({data}: {data: FleetChatElementData["default-activity"]}) {
  return <div><ActivityRow data={data} annotation={null} />
    {data.notice ? <p className="pb-lg text-label text-muted-foreground">{data.notice}</p> : null}
  </div>;
}

function ActivityRow({data, annotation, wokeOnSchedule}: {data: ActivityElementData; annotation: ReactNode; wokeOnSchedule?: boolean}) {
  const senderLabel = useSenderLabel();
  const {details} = data;
  const markdown = details.kind === "message" || details.kind === "report" ? details.text : "";
  const body = markdown ? <FleetMarkdown expandable external>{markdown}</FleetMarkdown> : null;
  const sender = senderLabelFor(data.actor, senderLabel);
  return <FleetActivityRow sender={sender} createdAt={data.createdAt}
    detailsLabel={sender === SENDER.TASK_REPORT ? "Report details" : undefined}
    title={data.title} wokeOnSchedule={wokeOnSchedule} headline={data.headline} outcome={data.outcome} failed={data.failed} messageRole="system"
    annotation={body ? <>{body}{annotation}</> : annotation}>
    {details.kind === "payload" || details.kind === "report" ? <FleetPayloadDisclosure json={details.json} inline /> : null}
  </FleetActivityRow>;
}

function SourceLink({source}: {source: NonNullable<ActivityElementData["source"]>}) {
  return <ActivityLink><a href={source.href} target="_blank" rel="noreferrer noopener">
    {source.repositoryReference ? <GitPullRequestIcon aria-hidden="true" /> : null}{source.label}
  </a></ActivityLink>;
}

function ActivityLink({children}: {children: ReactNode}) {
  return <Button asChild variant="link" size="sm" className="h-auto min-h-11 gap-xs px-sm text-foreground underline decoration-border-strong underline-offset-2 hover:decoration-foreground sm:min-h-9">
    {children}
  </Button>;
}
