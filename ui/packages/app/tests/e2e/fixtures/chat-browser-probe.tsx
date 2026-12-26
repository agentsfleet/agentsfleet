import {useState} from "react";
import {firstTenantWorkspace} from "@/lib/api/workspaces";
import {AppRouterContext} from "next/dist/shared/lib/app-router-context.shared-runtime";
import {AccountSetup} from "@/app/(entry)/AccountSetup";
import EntryError from "@/app/(entry)/error";
import { registerBrowserTokenSource } from "@/lib/auth/browser-api";
import { ChatAlignmentFixture, FleetSampleFixture, LoadingReplyFixture } from "./chat-alignment-probe";
import { ChatAddressFixture, FleetSteerRowFixture, FleetStopFixture } from "./chat-address-probe";
import {ThemeProvider} from "next-themes";
import { createRoot } from "react-dom/client";
import { ActivityFixture } from "./chat-activity-probe";
import { SenderLabelProvider } from "@/components/domain/activity/messages/FleetMessageRow";
import { IntegrationActivityElement } from "@/components/domain/activity/messages/FleetActivityElements";
import { ChatFailure } from "@/components/domain/shared/chat/ChatFailure";
import { DurableTaskFixture } from "./task-browser-probe";
import { TaskProgressFixture } from "./task-progress-probe";
import { ChatScrollFixture } from "./chat-scroll-probe";
import { ScheduleFixture } from "./schedule-browser-probe";
import { RefreshVisualFixture } from "./refresh-visual-probe";
import { AccountSettingsFixture } from "./account-settings-probe";
import { ResourceSettingsFixture } from "./resource-settings-probe";
import { ResourcePagesFixture } from "./resource-pages-probe";
import { UsageBrowserFixture } from "./usage-browser-probe";
import { NewFleetFixture } from "./new-fleet-probe";
import { OAuthFacadeFixture } from "./oauth-facade-probe";

const root = document.getElementById("root");
if (!root) throw new Error("Chat fixture root is missing");
const query = new URLSearchParams(location.search);
// Only attachment scenarios exercise authenticated direct API traffic.
if (query.has("directFiles") || query.has("newFleet")) registerBrowserTokenSource(async () => "probe-session");
const MESSAGE_CREATED_AT = new Date("2026-11-01T13:00:00Z");
createRoot(root).render(<ThemeProvider attribute="data-theme" defaultTheme="dark" enableSystem={false}>
  {query.has("entryOutage") || query.has("entrySetup") ? <WorkspaceRecovery /> :
    query.has("oauth") ? <OAuthFacadeFixture device={query.get("oauth") === "device"} /> :
    query.has("address") ? <ChatAddressFixture /> : query.has("fleetSteer") ? <FleetSteerRowFixture report={query.get("fleetSteer") === "report"} /> : query.has("fleetStop") ? <FleetStopFixture /> : query.has("usage") ? <UsageBrowserFixture /> : query.has("resourcePages") ? <ResourcePagesFixture /> : query.has("resources") ? <ResourceSettingsFixture /> : query.has("accountSettings") ? <AccountSettingsFixture /> : query.has("visual") ? <RefreshVisualFixture /> : (query.has("newFleet") || query.has("research") || query.has("restoreChat")) ? <NewFleetFixture research={query.has("research")} /> : query.has("alignment") ? <ChatAlignmentFixture /> : query.has("scroll") ? <ChatScrollFixture /> : query.has("schedules") ? <ScheduleFixture /> : query.has("taskProgress") ? <TaskProgressFixture /> : query.has("durable_tasks") ? <DurableTaskFixture /> : query.has("messages") ? <MessagesFixture /> : query.has("activity") ? <ActivityFixture /> : query.has("loading") ? <LoadingReplyFixture state={query.get("loading") ?? "running"} /> : <FleetSampleFixture />}
</ThemeProvider>);

/** An incoming message and a failed request, as the fleet chat shows them. */
function MessagesFixture() {
  return <SenderLabelProvider senderLabel="ci-responder"><main className="min-h-dvh space-y-md bg-background p-lg text-foreground">
    <IntegrationActivityElement data={{turnId: "slack-message", actor: "slack:operator", status: "received", headline: "Message received",
      createdAt: MESSAGE_CREATED_AT, outcome: undefined, failed: false, source: null,
      details: {kind: "message", text: "Diagnose the failed title regression using the current source."}}} />
    <ChatFailure title="Couldn’t complete this request" description="The response was interrupted."
      details={<p>The connection to the model provider was lost mid-turn.</p>} />
  </main></SenderLabelProvider>;
}

/** Stand in for Next's retry boundary. Each failed server read remounts the
 * error page. Success opens the same composer used by the new fleet tests. */
function WorkspaceRecovery() {
  const [failures, setFailures] = useState(0);
  const [ready, setReady] = useState(false);
  if (ready) return <NewFleetFixture />;
  const retry = () => {
    void firstTenantWorkspace("probe-session").then(
      workspace => setReady(workspace !== null),
      () => setFailures(count => count + 1),
    );
  };
  if (query.has("entrySetup") && !failures) {
    const router = {bfcacheId: "setup", back() {}, forward() {}, refresh: retry, push() {}, replace() {}, async prefetch() {}};
    return <AppRouterContext value={router}><AccountSetup /></AppRouterContext>;
  }
  return <EntryError key={failures} error={new Error("Workspace unavailable")} retry={retry} />;
}
