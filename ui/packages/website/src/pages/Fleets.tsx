import { Button, DisplayLG, DisplayXL } from "@agentsfleet/design-system";
import { AiAppIcon, AiAppMarks } from "@agentsfleet/design-system/ai-app-icon";
import { AI_APPS, SETUP_PROMPT } from "@agentsfleet/design-system/ai-setup";
import { CopyIcon } from "@phosphor-icons/react/dist/ssr/Copy";
import { TerminalWindowIcon } from "@phosphor-icons/react/dist/ssr/TerminalWindow";
import { SIGNUP_LABEL } from "../lib/marketing-copy";
import { DEFAULT_WAITLIST_URL } from "../lib/site-links";

export default function Fleets({ signup = DEFAULT_WAITLIST_URL }: { signup?: string }) {
  return (
    <>
      <header className="guide-intro">
        <img src="/illustrations/guffy.webp" width="100" height="100" alt="" />
        <DisplayXL>Talk to your fleet from your AI app</DisplayXL>
        <p className="lead">Paste the prompt into your AI app. Sign in, choose a fleet and get its first reply.</p>
        <div className="setup-prompt">
          <AiAppMarks />
          <p>{SETUP_PROMPT}</p>
          <CopyAction label="Copy setup prompt" success="Setup prompt copied — paste into your agent" />
        </div>
      </header>
      <div className="guide-body">
        <ManualSetup />
        <TerminalSetup />
        <WorkspaceGuide signup={signup} />
      </div>
    </>
  );
}

function WorkspaceGuide({signup}: {signup: string}) {
  return (
    <>
      <section>
        <DisplayLG>Building your own integration?</DisplayLG>
        <p>The workspace API below uses separate credentials. Keep them out of chats and MCP settings.</p>
        <p>
          Need a workspace? Ask your teammate to open{" "}
          <a href={signup} data-source="agent_guide_signup" target="_blank" rel="noopener noreferrer">{SIGNUP_LABEL}</a>{" "}
          to request access. Once you have access, create a fleet and start with a task that needs no connected apps.
        </p>
      </section>
      <section id="handoff" aria-labelledby="handoff-title">
        <DisplayLG id="handoff-title">When to use a fleet</DisplayLG>
        <p>
          Choose a fleet that already has the instructions, tools, or history the job needs. The other agent can
          read the reply when it is ready.
        </p>
        <p>
          Your fleet reuses its approved access. If another fleet starts work that needs more access, a
          person reviews the request in the fleet conversation. <a href="https://docs.agentsfleet.net/fleets/approvals">How approvals work</a>
        </p>
      </section>
      <section id="authorization" aria-labelledby="authorization-title">
        <DisplayLG id="authorization-title">Connect to your workspace</DisplayLG>
        <p>
          Use your workspace ID and an API key authorized for that workspace. Set the <code>Authorization</code>{" "}
          header to <code>Bearer &lt;api_key&gt;</code> on requests to <code>https://api.agentsfleet.net</code>.
          Sending a message needs <code>fleet:write</code>. Reading the reply needs <code>fleet:read</code>.
        </p>
      </section>
      <ConversationGuide />
      <section id="saved-memory" aria-labelledby="saved-memory-title">
        <DisplayLG id="saved-memory-title">Read saved notes</DisplayLG>
        <p>
          With read access, list saved notes or search their keys and contents using <code>query</code>. To save
          an instruction, send your fleet a message.
        </p>
        <ul className="operations">
          <li>
            <strong>Read or search saved memory</strong>{" "}
            <code>{"GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/memories"}</code>
          </li>
        </ul>
      </section>
    </>
  );
}

function ManualSetup() {
  return (
    <details id="manual">
      <summary>Manual setup</summary>
      <p>Use these steps if your app asks for a Model Context Protocol (MCP) server.</p>
      <div data-options="" hidden>
        <fieldset className="app-choices">
          <legend>Choose your app</legend>
          {AI_APPS.map((app, index) => (
            <Button type="button" variant="outline" key={app.id} data-app={app.id} aria-pressed={index === 0}>
              <AiAppIcon app={app.id} />{app.name}
            </Button>
          ))}
        </fieldset>
        <p data-hint="" />
        <div className="command"><code /><CopyAction label="Copy" success="Copied" /></div>
      </div>
      <p data-fallback="">Run <code>agentsfleet ai-apps</code> in the terminal to see the published address. If your server has no address, AI app access is unavailable.</p>

      <p>Before you approve, check the app’s name, who identified it and where access goes. Deny unexpected requests.</p>
      <p>Ask your app to list your fleets. Choose one and ask it “What can you help me with?”</p>
      <details>
        <summary>Instructions for coding agents</summary>
        <p>Use browser sign-in for the hosted MCP service. Do not ask for an API key or install a command-line tool.
          If the setup prompt specifies a deployment, use only its MCP server. Otherwise read <code>resource</code> from <a href="https://api.agentsfleet.net/.well-known/oauth-protected-resource">https://api.agentsfleet.net/.well-known/oauth-protected-resource</a>.
          Stop if absent or invalid. Accept only an HTTPS host with the exact path <code>/mcp</code>, without credentials, query or fragment.</p>
        <p>Reuse an existing matching connection. Otherwise show the user the proposed change. With their approval,
          add agentsfleet as a remote HTTP server in this app, preserving other entries. Hosted sign-in requires
          a Client ID Metadata Document (CIMD). Open the app’s OAuth flow and wait for the user to approve.</p>
        <p>Call <code>list_tenant_workspaces</code> and <code>list_fleets</code>. Let the user choose the workspace and fleet.
          If none exists, point them to New fleet. If read-only, offer to read an existing turn. Otherwise use
          <code> post_fleet_message</code> once with the selected IDs, the requested question and a fresh <code>operation_id</code>.
          Reuse that ID on retries. Read <code>get_fleet_turn</code> with <code>folded_into_turn_id</code> if present,
          otherwise <code>turn_id</code>. Wait for completion and show the actual reply or explain the failure.</p>
      </details>
    </details>
  );
}

function TerminalSetup() {
  return (
    <section id="terminal" aria-labelledby="terminal-title">
      <DisplayLG id="terminal-title"><TerminalWindowIcon aria-hidden="true" /> Use the terminal</DisplayLG>
      <p>Install the agentsfleet command-line tool in your shell.</p>
      <div className="command"><code>curl -fsSL https://agentsfleet.dev | bash</code><CopyAction label="Copy" success="Installer copied" /></div>
      <p>Then run <code>agentsfleet ai-apps</code> for the server URL. Installation alone gives no app access.</p>
    </section>
  );
}

function ConversationGuide() {
  return (
    <section id="conversation" aria-labelledby="conversation-title">
      <DisplayLG id="conversation-title">Send a job and read the reply</DisplayLG>
      <p>
        Send a message using the fleet ID and save the <code>turn_id</code> the API returns.
        Messages are listed newest first. Match that ID and read <code>response_text</code> for the reply.
        If the reply is <code>null</code>, check the turn’s <code>status</code> and <code>failure_label</code>.
      </p>
      <ul className="operations">
        <li>
          <strong>Send work to an existing fleet</strong>{" "}
          <code>{"POST /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages"}</code>
        </li>
        <li>
          <strong>Read messages and replies</strong>{" "}
          <code>{"GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages"}</code>
        </li>
        <li>
          <strong>Check one turn</strong>{" "}
          <code>{"GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/turns/{turn_id}"}</code>
        </li>
        <li>
          <strong>Create a new fleet</strong> <code>{"POST /v1/workspaces/{workspace_id}/fleets"}</code>
        </li>
      </ul>
      <p>
        When you retry a request, reuse the same <code>operation_id</code> and request body. For a message, keep the same sender.
        To create a fleet with its own instructions and history, use a new UUIDv7 as its <code>operation_id</code>.{" "}
        <a href="/openapi.json">OpenAPI specification</a>
      </p>
    </section>
  );
}

function CopyAction({ label, success }: { label: string; success: string }) {
  return (
    <span className="copy-action">
      <Button type="button" hidden data-copy={success}><CopyIcon aria-hidden="true" />{label}</Button>
      <output />
    </span>
  );
}
