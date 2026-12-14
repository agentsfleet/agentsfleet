import { SIGNUP_LABEL } from "../lib/marketing-copy";
import { Button, DisplayXL, Section } from "@agentsfleet/design-system";
import { ArrowRightIcon } from "@phosphor-icons/react/dist/ssr/ArrowRight";
import { MoonStarsIcon } from "@phosphor-icons/react/dist/ssr/MoonStars";
import { PlayIcon } from "@phosphor-icons/react/dist/ssr/Play";
import { ShieldCheckIcon } from "@phosphor-icons/react/dist/ssr/ShieldCheck";
import { linkTracking } from "../analytics/link-tracking";
import { Panorama } from "./Panorama";

export function Hero({ waitlistUrl, replay }: { waitlistUrl: string; replay: () => void }) {
  const demo = linkTracking("hero_demo", "hero", "release_demo");
  return (
    <Section className="hero" aria-labelledby="title">
      <div className="wrap hero-content">
        <div className="pitch">
          <span id="who-its-for"><MoonStarsIcon aria-hidden="true" />Your autonomous software factory</span>
          <DisplayXL id="title">Close the tab. <br /><em>Stay in the loop.</em></DisplayXL>
          <p className="intro">Guffy leads a team of AI agents that fix bugs, test changes and watch production after you deploy.</p>
          <div className="hero-actions">
            <a className="button" href={waitlistUrl} target="_blank" rel="noopener noreferrer"
              {...linkTracking("hero_signup", "hero", "signup")}>
              {SIGNUP_LABEL} <ArrowRightIcon aria-hidden="true" weight="bold" />
            </a>
            <a className="watch" href="#how-it-works" data-source={demo["data-source"]} onClick={() => { demo.onClick(); replay(); }}>
              <PlayIcon weight="fill" aria-hidden="true" /> Watch the demo
            </a>
          </div>
          <p className="assurance"><ShieldCheckIcon aria-hidden="true" /> Sandboxed code. You control tool access.</p>
        </div>
      </div>
      <Flight />
    </Section>
  );
}

function Flight() {
  return (
    <figure className="flight">
      <div className="landscape">
        <div className="orb" aria-hidden="true" />
        <Panorama />
        <div className="bird">
          <img src="/illustrations/guffy.webp" alt="Guffy, the bird in the headset, flying over a mountain lake."
            width="1080" height="1080" fetchPriority="high" />
          <Button variant="ghost" type="button" className="flight-replay" aria-label="Replay Guffy’s flight" title="Replay Guffy’s flight"
            onClick={event => {
              const flight = event.currentTarget.closest(".flight");
              if (!flight?.getAnimations) return;
              for (const animation of flight.getAnimations({ subtree: true })) {
                animation.currentTime = 0;
                animation.play();
              }
            }} />
        </div>
      </div>
    </figure>
  );
}
