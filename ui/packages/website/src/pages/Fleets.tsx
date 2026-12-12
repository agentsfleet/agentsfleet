import { SIGNUP_LABEL } from "../lib/marketing-copy";
import { DEFAULT_WAITLIST_URL } from "../lib/site-links";

export default function Fleets({ signup = DEFAULT_WAITLIST_URL }: { signup?: string }) {
  return (
    <>
      <header className="guide-intro">
        <h1>Connect another AI agent to your fleet</h1>
        <p className="lead">
          An agent with workspace API access can send your fleet a job and read the reply in the same conversation.
        </p>
        <p>
          Need a workspace? Ask your teammate to open{" "}
          <a href={signup} data-source="agent_guide_signup" target="_blank" rel="noopener noreferrer">{SIGNUP_LABEL}</a>{" "}
          to request access. Once you have access, create a fleet and start with a task that needs no connected apps.
        </p>
      </header>
      <div className="guide-body">
        <section id="handoff" aria-labelledby="handoff-title">
          <h2 id="handoff-title">When to use a fleet</h2>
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
          <h2 id="authorization-title">Connect to your workspace</h2>
          <p>
            Use your workspace ID and an API key authorized for that workspace. Set the <code>Authorization</code>{" "}
            header to <code>Bearer &lt;api_key&gt;</code> on requests to <code>https://api.agentsfleet.net</code>.
            Sending a message needs <code>fleet:write</code>. Reading the reply needs <code>fleet:read</code>.
          </p>
        </section>
        <ConversationGuide />
        <section id="saved-memory" aria-labelledby="saved-memory-title">
          <h2 id="saved-memory-title">Read saved notes</h2>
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
      </div>
    </>
  );
}

function ConversationGuide() {
  return (
    <section id="conversation" aria-labelledby="conversation-title">
      <h2 id="conversation-title">Send a job and read the reply</h2>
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
