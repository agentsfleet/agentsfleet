import { DisplayLG } from "@agentsfleet/design-system";
import { Guffy } from "./Guffy";

export function Security() {
  return (
    <section className="section wrap security" id="security" aria-labelledby="security-title">
      <div className="section-copy">
        <DisplayLG id="security-title">You set the limits.</DisplayLG>
        <p>The agent runs code in a Firecracker sandbox. The runner keeps credentials outside it.</p>
        <p>Your fleet can use the access you approved when you connected an app. You can revoke access per agent.</p>
        <a className="text-link" href="https://docs.agentsfleet.net/fleets/tools">Read the security docs</a>
        <p id="decisions"><a href="https://docs.agentsfleet.net/fleets/approvals">Review access requests</a></p>
      </div>

      <div className="security-card">
        <div className="boundary">
          <div className="boundary-node sandbox">
            <Guffy />
            <div><strong>Sandbox</strong><span>Code and tests</span></div>
          </div>
          <span className="connection-arrow" aria-hidden="true">→</span>
          <span className="sr-only">Tool requests go to the runner.</span>
          <div className="boundary-node runner">
            <span className="lock-icon" aria-hidden="true"></span>
            <div><strong>Runner</strong><span>Tool credentials</span></div>
          </div>
        </div>

        <fieldset className="network">
          <legend>Network access</legend>
          <input className="sr-only" type="radio" name="network-mode" id="mode-restrict" aria-describedby="restrict-note" defaultChecked />
          <input className="sr-only" type="radio" name="network-mode" id="mode-packages" aria-describedby="packages-note" />
          <input className="sr-only" type="radio" name="network-mode" id="mode-allow" aria-describedby="allow-note" />
          <div className="network-options">
            <label htmlFor="mode-restrict">Restrict</label>
            <label htmlFor="mode-packages">Packages</label>
            <label htmlFor="mode-allow">Allow all</label>
          </div>
          <div className="network-explanations">
            <p id="restrict-note" className="mode-restrict">Approved hosts only. General web access stays off.</p>
            <p id="packages-note" className="mode-packages">Adds access to approved package registries.</p>
            <p id="allow-note" className="mode-allow">Allows public HTTPS and enabled remote tools.</p>
          </div>
        </fieldset>
      </div>
    </section>
  );
}
