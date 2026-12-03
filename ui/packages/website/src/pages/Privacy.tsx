import { LEGAL_HEADING, LegalPage } from "./LegalPage";
import { List, ListItem } from "@agentsfleet/design-system";
import { SUPPORT_EMAIL } from "../lib/contact";

/*
 * Privacy — single-column long-form prose. Per DESIGN_SYSTEM.md §Layout
 * docs: ~68ch measure, Manrope section headings and body.
 */
export default function Privacy() {
  return (
    <LegalPage title="Privacy Policy" updated="December 3, 2026" testId="privacy-page">
      <AccountData />

      <FleetData />

      <h2 className={LEGAL_HEADING}>3. How we use your information</h2>
      <List className="pl-6">
        <ListItem>Authenticate and authorize access to your workspaces.</ListItem>
        <ListItem>Measure usage and calculate charges for hosted work.</ListItem>
        <ListItem>Monitor service health and investigate operational issues.</ListItem>
        <ListItem>Send transactional notifications (run completions, failures, billing).</ListItem>
      </List>

      <h2 className={LEGAL_HEADING}>4. Data retention</h2>
      <p>
        Run transition logs and audit trails are retained for the lifetime of your account. Upon
        account deletion, all workspace metadata and logs are permanently removed within 30 days.
      </p>

      <ServiceProviders />

      <h2 className={LEGAL_HEADING}>6. Cookies and local storage</h2>
      <p>We use a small number of first-party identifiers to operate the site:</p>
      <List className="pl-6">
        <ListItem><strong className="text-text font-medium">Authentication</strong> — session cookies set by Clerk to keep you signed in.</ListItem>
        <ListItem><strong className="text-text font-medium">Analytics</strong> — a PostHog-managed identifier in <code className="font-mono text-text">localStorage</code> on the marketing site. It is not a cookie and does not contain personal information.</ListItem>
      </List>
      <p>
        We do not set a tracking cookie for analytics, run third-party advertising trackers, or use
        cross-site cookies / re-targeting pixels. To opt out of analytics, block{" "}
        <code className="font-mono text-text">us.i.posthog.com</code> in your browser or content
        blocker — the site continues to function normally without it.
      </p>

      <h2 className={LEGAL_HEADING}>7. Contact</h2>
      <p>
        For privacy inquiries, contact{" "}
        <a href={`mailto:${SUPPORT_EMAIL}`} className="text-pulse underline underline-offset-4">
          {SUPPORT_EMAIL}
        </a>
        .
      </p>
    </LegalPage>
  );
}

function AccountData() {
  return (
    <>
      <h2 className={LEGAL_HEADING}>1. Information we collect</h2>
      <p>agentsfleet collects the information needed to run your account and fleets.</p>
      <List className="pl-6">
        <ListItem><strong className="text-text font-medium">Account details.</strong> Our sign-in provider, Clerk, manages your email address and sign-in credentials.</ListItem>
        <ListItem><strong className="text-text font-medium">Workspace settings.</strong> We store fleet settings, connected repositories and the access you grant.</ListItem>
        <ListItem><strong className="text-text font-medium">Usage records.</strong> We record runs, model usage and errors to measure charges and keep the service reliable.</ListItem>
      </List>
    </>
  );
}

function FleetData() {
  return (
    <>
      <h2 className={LEGAL_HEADING}>2. What happens to chats, memory and code</h2>
      <p>
        In chat, a model output is the answer the AI model generates. agentsfleet saves your message and
        the fleet’s reply in the conversation, where people with permission to read the fleet can see them.
        Posting a comment or publishing a change to GitHub is a
        separate action that requires repository access.
      </p>
      <List className="pl-6">
        <ListItem><strong className="text-text font-medium">Run history.</strong> A run can record which tools the fleet used, their inputs and results, and the paths of files it changed.</ListItem>
        <ListItem><strong className="text-text font-medium">Memory.</strong> A fleet keeps its notes and pinned instructions for later runs. Turning off sharing stops it from publishing new notes. Notes it already shared stay visible to fleets with read access in the same workspace. People with permission to edit the fleet can delete its notes in the dashboard.</ListItem>
        <ListItem><strong className="text-text font-medium">Source code.</strong> When you grant repository access, the runner can fetch a copy of the approved repository and check it out in the fleet’s sandbox. To resume work, agentsfleet can save an encrypted checkpoint containing workspace files and conversation history.</ListItem>
        <ListItem><strong className="text-text font-medium">Provider keys.</strong> If you add a model provider key to your workspace, agentsfleet stores it encrypted and uses it to authenticate requests to that provider.</ListItem>
      </List>
    </>
  );
}

function ServiceProviders() {
  return (
    <>
      <h2 className={LEGAL_HEADING}>5. Third-party services</h2>
      <List className="pl-6">
        <ListItem><strong className="text-text font-medium">Clerk</strong> — identity and authentication.</ListItem>
        <ListItem><strong className="text-text font-medium">Model providers.</strong> The provider serving your fleet’s model receives the prompt. It can include earlier messages, saved instructions and tool results from the job.</ListItem>
        <ListItem><strong className="text-text font-medium">Connected apps.</strong> When the fleet uses an app you have authorized, that service receives the data sent for that action, such as the text of a comment.</ListItem>
        <ListItem><strong className="text-text font-medium">Web search and reading.</strong> When a fleet searches the web, a search provider receives its search terms. When it reads a public page, a page-reading provider may receive the requested URL.</ListItem>
        <ListItem>
          <strong className="text-text font-medium">PostHog</strong> — product analytics. Captures pageviews,
          anonymized interaction events (clicks, form submissions with values masked), and
          performance metrics. Stores a first-party identifier in{" "}
          <code className="font-mono text-text">localStorage</code> (no tracking cookie) so we can
          recognize a returning visitor on the marketing site. Known bots are auto-tagged and
          excluded from human-traffic insights. PostHog data is hosted on US infrastructure
          (<code className="font-mono text-text">us.i.posthog.com</code>).
        </ListItem>
        <ListItem><strong className="text-text font-medium">Vercel</strong> — website hosting.</ListItem>
      </List>
    </>
  );
}
