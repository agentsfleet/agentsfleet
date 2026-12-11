import { DisplayLG } from "@agentsfleet/design-system";
import { Guffy } from "./Guffy";
import { UseCases } from "./UseCases";

export function Connections() {
  return (
    <section id="works-with" className="section workflows" aria-labelledby="connections-title">
      <div className="wrap">
        <DisplayLG id="connections-title">What would you hand off?</DisplayLG>
        <div className="workflow-grid">
          <article className="workflow-card">
            <div className="workflow-picture build">
              <div className="workflow-app"><img src="/illustrations/github-black.svg" width="21" height="21" alt="" /> GitHub</div>
              <span className="workflow-event">Build fails</span>
              <span className="workflow-route" aria-hidden="true"><Guffy /></span>
              <strong className="workflow-result"><span className="passed" aria-hidden="true">✓</span> Tested fix</strong>
            </div>
            <h3>Repair a build</h3>
          </article>

          <article className="workflow-card">
            <div className="workflow-picture issue">
              <div className="workflow-app"><img src="/illustrations/linear.svg" width="21" height="21" alt="" /> Linear</div>
              <span className="workflow-event">New bug report</span>
              <span className="workflow-route" aria-hidden="true"><Guffy /></span>
              <strong className="workflow-result">Priority and likely cause</strong>
            </div>
            <h3>Triage new bugs</h3>
          </article>

          <article className="workflow-card">
            <div className="workflow-picture chat">
              <div className="workflow-app"><img src="/illustrations/slack.png" width="21" height="21" alt="" /> Slack</div>
              <span className="workflow-event">“How do I deploy?”</span>
              <span className="workflow-route" aria-hidden="true"><Guffy /></span>
              <strong className="workflow-result">Runbook in the thread</strong>
            </div>
            <h3>Answer team questions</h3>
          </article>
        </div>
        <details className="more-examples">
          <summary>More examples and screenshots</summary>
          <UseCases />
        </details>
        <div className="connection-access">
          <p>The account owner connects apps and chooses what they can access.</p>
          <a className="guide-link" href="https://docs.agentsfleet.net/fleets/connectors">
            Connect an app
          </a>
        </div>
        <AgentHandoff />
      </div>
    </section>
  );
}

function AgentHandoff() {
  return (
    <article className="handoff-story" id="other-agents" aria-labelledby="handoff-heading">
      <h3 id="handoff-heading">Send work from another agent</h3>
      <figure className="exchange" aria-labelledby="exchange-title">
        <figcaption id="exchange-title" className="sr-only">
          A job and its reply through the workspace API
        </figcaption>
        <HandoffActor label="Other agent" />
        <ol className="exchange-trips">
          <li className="outbound">
            <span>Send a job</span>
            <span className="sr-only"> from the other agent to your fleet.</span>
            <svg viewBox="0 0 156 34" preserveAspectRatio="none" aria-hidden="true" focusable="false">
              <path d="M4 27C50 3 99 3 149 22" />
              <path d="m139 11 11 12-16 2" />
            </svg>
          </li>
          <li className="inbound">
            <svg viewBox="0 0 156 34" preserveAspectRatio="none" aria-hidden="true" focusable="false">
              <path d="M152 6C104 30 57 31 7 12" />
              <path d="M17 23 6 11l16-2" />
            </svg>
            <span>Read the reply</span>
            <span className="sr-only"> from the fleet when it is ready.</span>
          </li>
        </ol>
        <HandoffActor label="Your fleet" />
      </figure>
      <div className="exchange-copy">
        <p>
          Another agent can send a job through the workspace API and read the reply later. Your fleet uses its own
          saved instructions and approved tools.
        </p>
        <a className="guide-link" href="/agents">
          How to send work through the API
        </a>
      </div>
    </article>
  );
}

function HandoffActor({ label }: { label: string }) {
  return (
    <div className="exchange-actor">
      <Guffy />
      <span>{label}</span>
    </div>
  );
}
