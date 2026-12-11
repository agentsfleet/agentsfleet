import { DisplayLG } from "@agentsfleet/design-system";
import { linkTracking } from "../analytics/link-tracking";
import { SiteFooter } from "../components/SiteFooter";
import { CommonQuestions } from "../landing/CommonQuestions";
import { Connections } from "../landing/Connections";
import { LandingHeader } from "../landing/Navigation";
import { ReleaseDemo } from "../landing/ReleaseDemo";
import { Security } from "../landing/Security";

export default function Home({ waitlistUrl }: { waitlistUrl: string }) {
  return (
    <>
      <a className="skip" href="#content">Skip to content</a>
      <LandingHeader waitlistUrl={waitlistUrl} />
      <main id="content" tabIndex={-1}>
        <ReleaseDemo waitlistUrl={waitlistUrl} />
        <Security />
        <Connections />
        <section className="wrap memory-note" id="memory" aria-labelledby="memory-title">
          <div>
            <DisplayLG id="memory-title">Keep the rules you repeat</DisplayLG>
            <p>Pin instructions for future runs. Share notes with the agents you choose.</p>
            <a className="guide-link" href="https://docs.agentsfleet.net/memory">Read about fleet memory</a>
          </div>
          <blockquote>“Run the smoke tests before every release.”</blockquote>
        </section>
        <section className="section wrap" aria-labelledby="signup-title">
          <div className="signup">
            <div>
              <DisplayLG id="signup-title">Start with one task.</DisplayLG>
              <p>Sign up for early access.</p>
              <a className="button button-dark" href={waitlistUrl} target="_blank" rel="noopener noreferrer"
                {...linkTracking("closing_signup", "closing", "signup")}>
                Try agentsfleet <span aria-hidden="true">→</span>
              </a>
            </div>
            <div className="guffy-signup" aria-hidden="true" />
          </div>
        </section>
        <CommonQuestions />
      </main>
      <SiteFooter />
    </>
  );
}
