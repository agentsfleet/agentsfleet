import { linkTracking } from "../analytics/link-tracking";
import { DisplayLG } from "@agentsfleet/design-system";
import { ArrowRightIcon } from "@phosphor-icons/react/dist/ssr/ArrowRight";
import { KeyIcon } from "@phosphor-icons/react/dist/ssr/Key";
import { ShieldCheckIcon } from "@phosphor-icons/react/dist/ssr/ShieldCheck";
import { Guffy } from "./Guffy";

export function Security() {
  return (
    <section className="section wrap security" id="security" aria-labelledby="security-title">
      <div className="section-copy">
        <ShieldCheckIcon className="security-mark" aria-hidden="true" />
        <DisplayLG id="security-title">You control access.</DisplayLG>
        <p>Your agents run code in isolated Firecracker virtual machines. Credentials stay outside the sandbox.</p>
        <p>Choose what each connected app can do. Revoke access for one agent without interrupting the others.</p>
        <div id="decisions">
          <a className="guide-link" href="https://docs.agentsfleet.net/fleets/tools"
            {...linkTracking("security_tools", "security", "tools")}>Read the security docs</a>
          <a className="guide-link" href="https://docs.agentsfleet.net/fleets/approvals"
            {...linkTracking("security_approvals", "security", "approvals")}>Review access requests</a>
        </div>
      </div>
      <div className="security-card">
        <div className="boundary">
          <div className="boundary-node sandbox">
            <Guffy />
            <div><strong>Sandbox</strong><span>Code and tests</span></div>
          </div>
          <ArrowRightIcon aria-hidden="true" />
          <span className="sr-only">Tool requests go to the runner.</span>
          <div className="boundary-node runner">
            <KeyIcon aria-hidden="true" />
            <div><strong>Runner</strong><span>Tool credentials</span></div>
          </div>
        </div>
        <NetworkExample />
      </div>
    </section>
  );
}

function NetworkExample() {
  return (
    <fieldset className="network">
      <legend>Try a network policy</legend>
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
  );
}
