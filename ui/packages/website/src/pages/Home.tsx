import { DisplayLG, DisplayXL } from "@agentsfleet/design-system";
import { linkTracking } from "../analytics/link-tracking";
import { CommonQuestions } from "../landing/CommonQuestions";
import { Connections } from "../landing/Connections";
import { LandingHeader } from "../landing/Navigation";
import { SiteFooter } from "../components/SiteFooter";
import { Workflow } from "../landing/Workflow";

type HomeProps = { waitlistUrl: string };

export default function Home({ waitlistUrl }: HomeProps) {
  return (
    <>
      <a className="skip" href="#content">
        Skip to content
      </a>
      <LandingHeader waitlistUrl={waitlistUrl} />
      <main id="content" tabIndex={-1}>
        <Hero waitlistUrl={waitlistUrl} />
        <Audience />
        <Workflow />
        <Memory />
        <Connections />
        <CommonQuestions />
      </main>
      <SiteFooter />
    </>
  );
}

function Hero({ waitlistUrl }: HomeProps) {
  return (
    <section className="hero" aria-labelledby="title">
      <div className="wrap">
        <div className="hero-copy">
          <DisplayXL id="title">
            A personal AI agent for <em>recurring work.</em>
          </DisplayXL>
          <p>
            A fleet is one agent with an ongoing job. You choose when it runs. It follows your saved instructions
            and posts each result in the same conversation.
          </p>
          <div className="hero-action">
            <a
              className="button"
              href={waitlistUrl}
              target="_blank"
              rel="noopener noreferrer"
              {...linkTracking("hero_signup", "hero", "signup")}
              aria-describedby="access-note"
            >
              Get in touch
            </a>
            <span id="access-note">Early-access waitlist</span>
          </div>
        </div>
      </div>
      <div className="hero-art" aria-hidden="true">
        <img src="/illustrations/paper-flock.webp" alt="" width="1500" height="1000" fetchPriority="high" />
      </div>
    </section>
  );
}

function Audience() {
  return (
    <section id="who-its-for" className="audience" aria-labelledby="audience-title">
      <div className="wrap audience-layout">
        <div className="audience-copy">
          <DisplayLG id="audience-title">Who is it for?</DisplayLG>
          <p className="audience-intro">
            People in engineering, product, and operations who handle the same work week after week.
          </p>
          <div className="audience-roles">
            <article>
              <svg className="role-icon" viewBox="0 0 32 32" aria-hidden="true" focusable="false">
                <circle cx="16" cy="10.2" r="4.4" />
                <path d="M6.8 26v-2.3a9.2 9.2 0 0 1 18.4 0V26z" />
              </svg>
              <div>
                <h3>For you</h3>
                <p>Tell your fleet what a good result looks like and which tools it can use.</p>
              </div>
            </article>
            <article>
              <svg className="role-icon" viewBox="0 0 32 32" aria-hidden="true" focusable="false">
                <circle cx="12.3" cy="10.7" r="4" />
                <path d="M3.7 25.8v-1.6a8.6 8.6 0 0 1 17.2 0v1.6zM20 7.1a4 4 0 0 1 0 7.7m3.7 3.7a7.2 7.2 0 0 1 4.6 6.8v.5" />
              </svg>
              <div>
                <h3>For your team</h3>
                <p>In a shared workspace, teammates can read past results and review requests for access.</p>
              </div>
            </article>
          </div>
        </div>
        <figure className="audience-art">
          <img
            src="/illustrations/shared-folio.webp"
            width="1200"
            height="800"
            alt="Two hands pass a folded paper bird over a notebook."
            loading="lazy"
            decoding="async"
          />
        </figure>
      </div>
    </section>
  );
}

function Memory() {
  return (
    <section id="memory" aria-labelledby="memory-title">
      <div className="wrap memory-spread">
        <div className="memory-lead">
          <DisplayLG id="memory-title">
            What does my fleet <em>remember?</em>
          </DisplayLG>
          <p>Ask your fleet to save a preference, decision, or instruction. It can use that note on later runs.</p>
          <a className="guide-link" href="https://docs.agentsfleet.net/memory">
            Read about fleet memory
          </a>
        </div>
        <div className="memory-notes">
          <article>
            <h3>Update a note</h3>
            <p>
              Ask your fleet to change a note. Open <strong>Remembers</strong> on its page to review or remove
              pinned instructions.
            </p>
          </article>
          <article>
            <h3>Share notes with other fleets</h3>
            <p>
              Each fleet keeps its own notes. You choose which fleets can share notes with the workspace and which
              can read them.
            </p>
          </article>
        </div>
      </div>
    </section>
  );
}
