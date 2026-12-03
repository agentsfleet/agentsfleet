import { linkTracking } from "../analytics/link-tracking";
import { DOCS_URL, GITHUB_URL } from "../lib/site-links";

export function LandingHeader({ waitlistUrl }: { waitlistUrl: string }) {
  return (
    <header className="masthead">
      <div className="wrap mast">
        <a
          className="wordmark"
          data-testid="brand-link"
          href="#top"
          aria-label="agentsfleet home"
          {...linkTracking("header_home", "header", "home")}
        >
          <img src="/favicon.svg" width="34" height="34" alt="" />
          agentsfleet
        </a>
        <MainNavigation />
        <div className="mast-actions">
          <a
            className="repo-link"
            href={GITHUB_URL}
            title="Open source on GitHub"
            {...linkTracking("header_github", "header", "github")}
          >
            <img src="/illustrations/github-white.svg" alt="" width="24" height="24" />
            <span className="sr-only">Open source on GitHub</span>
          </a>
          <a
            className="button quiet"
            data-testid="header-install-cta"
            href={waitlistUrl}
            target="_blank"
            rel="noopener noreferrer"
            {...linkTracking("header_signup", "header", "signup")}
            aria-describedby="access-note"
          >
            Get in touch
          </a>
        </div>
      </div>
    </header>
  );
}

function MainNavigation() {
  return (
    <nav className="primary" aria-label="Main navigation">
      <a href="#who-its-for" {...linkTracking("header_audience", "header", "audience")}>
        Who it's for
      </a>
      <a href="#how-it-works" {...linkTracking("header_nav_product", "header", "product")}>
        How it works
      </a>
      <a href="#memory" {...linkTracking("header_memory", "header", "memory")}>
        Memory
      </a>
      <a href="#works-with" {...linkTracking("header_connections", "header", "connections")}>
        Use cases
      </a>
      <a href={`${DOCS_URL}/`} {...linkTracking("header_nav_docs", "header", "docs")}>
        Docs
      </a>
    </nav>
  );
}
