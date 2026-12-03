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

export function LandingFooter() {
  return (
    <footer className="foot">
      <div className="wrap">
        <a
          className="wordmark"
          href="#top"
          aria-label="agentsfleet home"
          {...linkTracking("footer_home", "footer", "home")}
        >
          <img src="/favicon.svg" width="34" height="34" alt="" />
          agentsfleet
        </a>
        <div className="foot-links">
          <nav className="project-links" aria-label="Open-source project">
            <a
              href={GITHUB_URL}
              target="_blank"
              rel="noopener noreferrer"
              {...linkTracking("footer_github", "footer", "github")}
            >
              Source on GitHub
            </a>
            <a
              href={`${GITHUB_URL}/blob/main/playbooks/SELF_HOST.md`}
              {...linkTracking("footer_self_host", "footer", "self_host")}
            >
              Self-hosting guide
            </a>
            <a
              href={`${GITHUB_URL}#contributing`}
              {...linkTracking("footer_contributing", "footer", "contributing")}
            >
              Contribute
            </a>
            <a
              href={`${GITHUB_URL}/blob/main/LICENSE`}
              {...linkTracking("footer_license", "footer", "license")}
            >
              MIT license
            </a>
          </nav>
          <nav aria-label="Resources and legal">
            <a href={`${DOCS_URL}/`} {...linkTracking("footer_docs", "footer", "docs")}>
              Documentation
            </a>
            <a href="/llms.txt" type="text/plain" {...linkTracking("footer_llms", "footer", "llms")}>
              Plain-text guide
            </a>
            <a
              href="/openapi.json"
              type="application/json"
              {...linkTracking("footer_openapi_json", "footer", "openapi_json")}
            >
              OpenAPI specification
            </a>
            <a href="/privacy" {...linkTracking("footer_privacy", "footer", "privacy")}>
              Privacy
            </a>
            <a href="/terms" {...linkTracking("footer_terms", "footer", "terms")}>
              Terms
            </a>
          </nav>
        </div>
      </div>
    </footer>
  );
}
