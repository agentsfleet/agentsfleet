import { SIGNUP_LABEL } from "../lib/marketing-copy";
import { Button, DisplayXL } from "@agentsfleet/design-system";
import { ArrowRightIcon } from "@phosphor-icons/react/dist/ssr/ArrowRight";
import { CheckIcon } from "@phosphor-icons/react/dist/ssr/Check";
import { PlayIcon } from "@phosphor-icons/react/dist/ssr/Play";
import { ShieldCheckIcon } from "@phosphor-icons/react/dist/ssr/ShieldCheck";
import { HeartbeatIcon } from "@phosphor-icons/react/dist/ssr/Heartbeat";
import { linkTracking } from "../analytics/link-tracking";
import { Agent } from "./Guffy";

export function Hero({ waitlistUrl, replay }: { waitlistUrl: string; replay: () => void }) {
  const demo = linkTracking("hero_demo", "hero", "release_demo");
  return (
    <section className="wrap hero" aria-labelledby="title">
      <div className="pitch">
        <span id="who-its-for">Your autonomous software factory</span>
        <DisplayXL id="title">Close the tab. <br /><em>Stay in the loop.</em></DisplayXL>
        <p className="intro">Guffy coordinates your agents. They push fixes, watch CI and keep checking production after you deploy.</p>
        <div className="hero-actions">
          <a className="button" href={waitlistUrl} target="_blank" rel="noopener noreferrer"
            {...linkTracking("hero_signup", "hero", "signup")}>
            {SIGNUP_LABEL} <ArrowRightIcon aria-hidden="true" weight="bold" />
          </a>
          <a className="watch" href="#how-it-works" data-source={demo["data-source"]} onClick={() => { demo.onClick(); replay(); }}>
            <PlayIcon weight="fill" aria-hidden="true" /> See the team work
          </a>
        </div>
        <p className="assurance"><ShieldCheckIcon aria-hidden="true" /> Sandboxed code. You control tool access.</p>
      </div>
      <Flight />
    </section>
  );
}

const HERO_TEAM = ["Build", "Watch"] as const;

function Flight() {
  return (
    <figure className="flight">
      <svg viewBox="0 0 600 475" fill="none" aria-hidden="true" className="flight-path">
        <path className="trail" d="M112 98C-10 100 -18 230 86 192S77 90 54 203C21 370 412 435 510 275S420 99 458 177Q474 204 541 169" />
        <path className="handoff" pathLength="1" d="M176 333 Q300 257 424 333" />
      </svg>
      <div className="bird">
        <img src="/illustrations/guffy.webp" alt="Guffy, the bird in the headset, coordinating Build and Watch." width="1080" height="1080" fetchPriority="high" />
      </div>
      <div className="squad" aria-hidden="true">
        {HERO_TEAM.map(role => <Agent key={role} role={role} />)}
      </div>
      <Button variant="ghost" type="button" className="flight-replay" aria-label="Replay Guffy’s flight" title="Replay Guffy’s flight"
        onClick={event => {
          const flight = event.currentTarget.closest(".flight");
          if (!flight?.getAnimations) return;
          for (const animation of flight.getAnimations({ subtree: true })) {
            animation.currentTime = 0;
            animation.play();
          }
        }} />
      <figcaption className="flight-status">
        <span className="sr-only">Fix pushed, then monitoring after deployment.</span>
        <span className="pushed" aria-hidden="true"><CheckIcon weight="bold" />Fix pushed</span>
        <span className="watching" aria-hidden="true"><HeartbeatIcon weight="bold" />On watch</span>
      </figcaption>
    </figure>
  );
}
