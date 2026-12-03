export function Workflow() {
  return (
    <section id="how-it-works" className="working" aria-labelledby="workflow-title">
      <div className="wrap process">
        <div className="section-intro">
          <h2 id="workflow-title">How a fleet works</h2>
          <p>
            Describe the job in chat. For work that spans several runs, ask for a{" "}
            <a href="https://docs.agentsfleet.net/fleets/running#inspect-current-work-in-chat">durable task</a>.
            It saves the goal and progress after you close the chat.
          </p>
        </div>
        <figure className="run-map" aria-labelledby="run-caption">
          <figcaption className="sr-only" id="run-caption">
            How a run starts, gets approval, and returns a result
          </figcaption>
          <ol className="run-flow">
            <li>
              <div className="stage">
                <span className="stage-icon">
                  <svg viewBox="0 0 32 32" aria-hidden="true" focusable="false">
                    <circle cx="16" cy="16" r="10.5" />
                    <path d="M16 9.7V16l4.8 2.7" />
                  </svg>
                </span>
                <h3>A run starts</h3>
                <p>A message, a schedule, or an event from a connected app starts a run.</p>
              </div>
            </li>
            <li>
              <div className="stage stage-core">
                <span className="stage-icon">
                  <img src="/favicon.svg" width="36" height="36" alt="" />
                </span>
                <h3>Your fleet does the work</h3>
                <p>Your fleet follows its saved instructions and uses the tools you approved.</p>
              </div>
              <details className="approval-node" id="decisions">
                <summary>
                  <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
                    <path d="m12 3 7.5 3.1v5.7c0 4.6-3.1 7.8-7.5 9.6-4.4-1.8-7.5-5-7.5-9.6V6.1z" />
                    <path d="m8.5 12 2.2 2.2 4.8-4.8" />
                  </svg>
                  <span>When does it ask me?</span>
                </summary>
                <p>
                  Your fleet pauses if it needs new access or an action needs your approval. Approve or deny the
                  request in the conversation.{" "}
                  <a href="https://docs.agentsfleet.net/fleets/approvals">How approvals work</a>
                </p>
              </details>
            </li>
            <li>
              <div className="stage">
                <span className="stage-icon">
                  <svg viewBox="0 0 32 32" aria-hidden="true" focusable="false">
                    <path d="M6 6.5h20v15.2H14.7L8 26v-4.3H6z" />
                    <path d="m12 14.1 2.7 2.7 5.4-5.4" />
                  </svg>
                </span>
                <h3>Review the result</h3>
                <p>
                  Read the reply in the same conversation. Ask a follow-up or adjust the instructions for next
                  time.
                </p>
              </div>
            </li>
          </ol>
        </figure>
      </div>
    </section>
  );
}
