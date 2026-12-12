import { SIGNUP_LABEL } from "../lib/marketing-copy";
import { CREATOR_URL, GITHUB_URL, MARKETING_SITE_URL } from "../lib/site-links";
import { faq } from "./faq";

export const structuredData = (signupUrl: string) => ({
  "@context": "https://schema.org",
  "@graph": [
    {
      "@type": "WebSite",
      "@id": `${MARKETING_SITE_URL}/#website`,
      creator: { "@type": "Person", name: "@indykish", url: CREATOR_URL },
      name: "agentsfleet",
      url: `${MARKETING_SITE_URL}/`,
    },
    {
      "@type": "SoftwareApplication",
      name: "agentsfleet",
      url: `${MARKETING_SITE_URL}/`,
      isBasedOn: {
        "@type": "SoftwareSourceCode",
        name: "agentsfleet runtime",
        codeRepository: GITHUB_URL,
        license: `${GITHUB_URL}/blob/main/LICENSE`,
      },
      applicationCategory: "BusinessApplication",
      potentialAction: {
        "@type": "RegisterAction",
        name: SIGNUP_LABEL,
        target: signupUrl,
      },
      operatingSystem: "Web",
      audience: {
        "@type": "Audience",
        audienceType: "People and teams in engineering, product, and operations who own recurring work",
      },
      description:
        "A fleet is a personal AI agent for recurring work. It can recall saved notes on later runs and use approved tools in its workspace.",
      featureList: [
        "Create a fleet from its first message",
        "Run on schedules and events",
        "Continue background tasks across runs",
        "Save and recall notes and pinned instructions across runs",
        "Share selected notes between permitted fleets in a workspace",
        "Answer a Slack mention in the same thread",
        "Wake on GitHub pull request events",
        "Connect Linear, Jira, and Zoho Desk",
        "Accept messages from authenticated HTTP API clients",
        "Approve and revoke tool access",
        "Delegate work between fleets in the same workspace",
        "Review spending by fleet",
      ],
      "@id": `${MARKETING_SITE_URL}/#software`,
    },
    {
      "@type": "FAQPage",
      "@id": `${MARKETING_SITE_URL}/#faq`,
      url: `${MARKETING_SITE_URL}/`,
      isPartOf: {
        "@id": `${MARKETING_SITE_URL}/#website`,
      },
      about: {
        "@id": `${MARKETING_SITE_URL}/#software`,
      },
      mainEntity: faq.map(({ question, answer }) => ({
        "@type": "Question",
        name: question,
        acceptedAnswer: { "@type": "Answer", text: answer },
      })),
    },
  ],
});
