"use client";

import { useFleetDurableTaskView } from "@/components/domain/tasks/FleetTaskProvider";
import { accessLost } from "@/components/domain/tasks/use-task-read";
import { WorkApprovals } from "../summary/WorkContextSections";
import type { BindFleetQuestion } from "../../approvals/FleetQuestion";

/** The current request reads through the authenticated fleet scope. Historical turns link here. */
export function FleetConversationApproval({bindQuestion}: {bindQuestion?: BindFleetQuestion}) {
  const view = useFleetDurableTaskView();
  if (!view?.subject || view.readOnly || !view.approvals || (view.read && accessLost(view.read.resource))) return null;
  return <WorkApprovals inline approvals={view.approvals} bindQuestion={bindQuestion}
    scope={{workspaceId: view.workspaceId, fleetId: view.fleetId, subject: view.subject, revision: view.approvalRevision ?? 0}} />;
}
