import { UseCases } from "./UseCases";

export function Connections() {
  return (
    <section id="works-with" aria-labelledby="connections-title">
      <div className="wrap connections">
        <div className="connection-heading">
          <h2 id="connections-title">What work can I hand to my fleet?</h2>
        </div>
        <UseCases />
        <div className="connection-access">
          <p>The account owner connects the apps. Each fleet asks for the access it needs.</p>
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
        <div className="exchange-actor">
          <img
            src="/illustrations/dispatch.webp"
            width="512"
            height="512"
            alt=""
            loading="lazy"
            decoding="async"
          />
          <span>Other agent</span>
        </div>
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
        <div className="exchange-actor">
          <img
            src="/illustrations/fleet-desk.webp"
            width="512"
            height="512"
            alt=""
            loading="lazy"
            decoding="async"
          />
          <span>Your fleet</span>
        </div>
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
