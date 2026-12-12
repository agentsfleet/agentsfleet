import { linkTracking } from "../analytics/link-tracking";
import { DisplayLG } from "@agentsfleet/design-system";
import { PushPinIcon } from "@phosphor-icons/react/dist/ssr/PushPin";
import { RobotIcon } from "@phosphor-icons/react/dist/ssr/Robot";
import { Guffy } from "./Guffy";
import { UseCases } from "./UseCases";

export function Connections() {
  return (
    <section id="works-with" className="section workflows" aria-labelledby="connections-title">
      <div className="wrap">
        <DisplayLG id="connections-title">What would you hand off?</DisplayLG>
        <UseCases />
        <div className="connection-access">
          <p>The account owner connects apps and chooses what they can access.</p>
          <a className="guide-link" href="https://docs.agentsfleet.net/fleets/connectors"
            {...linkTracking("connections_connectors", "connections", "connectors")}>Connect an app</a>
        </div>
        <div className="more-tools">
          <article className="memory-note" id="memory" aria-labelledby="memory-title">
            <h3 id="memory-title">Set the rules once</h3>
            <p>Pin instructions for future runs. Share notes with the agents you choose.</p>
            <a className="guide-link" href="https://docs.agentsfleet.net/memory"
              {...linkTracking("connections_memory", "connections", "memory")}>Read about fleet memory</a>
            <blockquote>
              <span><PushPinIcon weight="fill" aria-hidden="true" /> Pinned instruction</span>
              Run the smoke tests before every release.
            </blockquote>
          </article>
          <AgentHandoff />
        </div>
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
        <div className="exchange-actor"><RobotIcon aria-hidden="true" /><span>Other agent</span></div>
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
        <div className="exchange-actor"><Guffy /><span>Your fleet</span></div>
      </figure>
      <div className="exchange-copy">
        <p>
          Another agent can send a job through the workspace API and read the reply later. Your fleet uses its own
          saved instructions and approved tools.
        </p>
        <a className="guide-link" href="/agents"
            {...linkTracking("connections_agent_guide", "connections", "agent_guide")}>
          How to send work through the API
        </a>
      </div>
    </article>
  );
}
