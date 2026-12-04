import { Fragment, type ReactNode } from "react";

type ProductImage = {
  file: string;
  width: number;
  height: number;
};

type FleetJob = {
  id: string;
  label: string;
  title: string;
  glyph: ReactNode;
  apps: { name: string; mark: ReactNode }[];
  input: string;
  action: string;
  result: string;
  screenshot: ProductImage & { alt: string; caption: string; mobile?: ProductImage };
};

function Glyph({ children }: { children: ReactNode }) {
  return (
    <svg
      viewBox="0 0 24 24"
      aria-hidden="true"
      focusable="false"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {children}
    </svg>
  );
}

const jobs: FleetJob[] = [
  {
    id: "issue",
    label: "Triage an issue",
    title: "Triage an issue",
    input: "An issue you share with your fleet.",
    action: "Read the report, suggest a priority, and identify the next step.",
    result: "A triage comment in Linear or an updated work item in Jira.",
    glyph: (
      <Glyph>
        <rect x="4" y="3" width="16" height="18" rx="3" />
        <path d="M8 8h8M8 12h8M8 16h4" />
      </Glyph>
    ),
    apps: [
      { name: "Linear", mark: <img src="/illustrations/linear.svg" width="22" height="22" alt="" /> },
      { name: "Jira", mark: <img src="/illustrations/jira.svg" width="22" height="22" alt="" /> },
    ],
    screenshot: {
      file: "issue-brief.webp",
      width: 984,
      height: 464,
      alt: "Unsent task in the New fleet composer. Triage the issue I share. Summarize the problem, suggest a priority, and record the next step.",
      caption: "Task setup in agentsfleet",
    },
  },
  {
    id: "incident",
    label: "Investigate an alert",
    title: "Investigate an incident",
    input: "A Grafana alert you share with your fleet.",
    action: "Read the logs with an approved Grafana key, compare them with the deploy, and propose a fix.",
    result: "Evidence for a likely cause, a suggested fix, and a recovery check after you apply it.",
    glyph: (
      <Glyph>
        <path d="M3 14h4l2.7-7.5L14 18l2.3-6H21" />
      </Glyph>
    ),
    apps: [
      {
        name: "Grafana",
        mark: (
          <Glyph>
            <path d="M3 14h4l2.7-7.5L14 18l2.3-6H21" />
          </Glyph>
        ),
      },
    ],
    screenshot: {
      file: "incident-brief.webp",
      width: 984,
      height: 464,
      alt: "Unsent task in the New fleet composer. Investigate the Grafana alert I share. Check the evidence, propose a fix, and follow up after recovery.",
      caption: "Task setup in agentsfleet",
    },
  },
  {
    id: "support",
    label: "Reply to a ticket",
    title: "Draft a support reply",
    input: "Ticket text you paste from Zoho Desk.",
    action: "Use your saved support instructions to draft a reply and flag anything you need to confirm.",
    result: "A reply you can review and send in Zoho Desk.",
    glyph: (
      <Glyph>
        <path d="M3 8V5h18v4a3 3 0 0 0 0 6v4H3v-4a3 3 0 0 0 0-6z" />
        <path d="M9 9h6m-6 4h4" />
      </Glyph>
    ),
    apps: [{ name: "Zoho Desk", mark: <img src="/illustrations/zoho-desk.svg" width="22" height="22" alt="" /> }],
    screenshot: {
      file: "support-brief.webp",
      width: 984,
      height: 464,
      alt: "Unsent task in the New fleet composer. Draft a reply to the ticket I paste here. Flag anything I need to confirm before I send it in Zoho Desk.",
      caption: "Task setup in agentsfleet",
    },
  },
  {
    id: "pull-request",
    label: "Watch a pull request",
    title: "Follow a pull request through merge",
    input: "A pull request in a repository your fleet can read.",
    action: "Wait for the merge, check the build on the merged commit, and report the result.",
    result: "A build result in the conversation, with a link to the run.",
    glyph: (
      <Glyph>
        <circle cx="6" cy="5" r="2.1" />
        <circle cx="6" cy="19" r="2.1" />
        <circle cx="18" cy="19" r="2.1" />
        <path d="M6 7.5v9m12 0v-5a6 6 0 0 0-6-6h-1m3-3-3 3 3 3" />
      </Glyph>
    ),
    apps: [{ name: "GitHub", mark: <img src="/illustrations/github-black.svg" width="22" height="22" alt="" /> }],
    screenshot: {
      file: "merge-watch.webp",
      width: 1800,
      height: 1028,
      alt: "Merge watch is waiting for PR #58 to merge before checking the image build.",
      caption: "Merge watch in agentsfleet",
      mobile: { file: "merge-watch-detail.webp", width: 656, height: 1060 },
    },
  },
  {
    id: "slack",
    label: "Answer in Slack",
    title: "Answer a team question",
    input: "An @mention in a Slack channel your fleet follows.",
    action: "Read the thread and use saved instructions to answer the question.",
    result: "An answer in the same Slack thread, ready for a follow-up.",
    glyph: (
      <Glyph>
        <path d="M4 4h16v12H9l-5 4z" />
        <path d="M8 8h8m-8 4h5" />
      </Glyph>
    ),
    apps: [{ name: "Slack", mark: <img src="/illustrations/slack.png" width="22" height="22" alt="" /> }],
    screenshot: {
      file: "slack-brief.webp",
      width: 984,
      height: 464,
      alt: "Unsent task in the New fleet composer. Answer mentions in our connected Slack channel. Read the thread and reply there.",
      caption: "Task setup in agentsfleet",
    },
  },
];

function JobPanel({ job }: { job: FleetJob }) {
  const screenId = `screen-${job.id}`;
  return (
    <article className="job-panel" id={`job-${job.id}`} aria-labelledby={`job-${job.id}-title`}>
      <div className="job-edge job-start">
        <span className="edge-label">Starts with</span>
        <div className="work-apps">
          {job.apps.map(({ name, mark }) => (
            <Fragment key={name}>
              {mark}
              <span>{name}</span>
            </Fragment>
          ))}
        </div>
        <p>{job.input}</p>
      </div>
      <div className="job-core">
        <div className="job-brand">
          <img src="/favicon.svg" width="25" height="25" alt="" />
          Your fleet
        </div>
        <h3 id={`job-${job.id}-title`}>{job.title}</h3>
        <p>{job.action}</p>
        <ScreenshotPreview job={job} screenId={screenId} />
      </div>
      <div className="job-edge job-result">
        <span className="edge-label">
          <span className="result-icon">
            <Glyph>
              <path d="m5 12 4.3 4.3L19 6.5" />
            </Glyph>
          </span>
          What you get
        </span>
        <p>{job.result}</p>
      </div>
      <ScreenshotDialog job={job} screenId={screenId} />
    </article>
  );
}

export function UseCases() {
  return (
    <div className="job-gallery">
      <fieldset className="job-choices">
        <legend className="sr-only">Choose a job for your fleet</legend>
        {jobs.map((job) => (
          <Fragment key={job.id}>
            <input
              className="sr-only job-choice"
              type="radio"
              name="fleet-job"
              id={`pick-${job.id}`}
              aria-controls={`job-${job.id}`}
              defaultChecked={job.id === "issue"}
            />
            <label htmlFor={`pick-${job.id}`}>
              {job.glyph}
              {job.label}
            </label>
          </Fragment>
        ))}
      </fieldset>
      <div className="job-scenes">
        {jobs.map((job) => (
          <JobPanel key={job.id} job={job} />
        ))}
      </div>
    </div>
  );
}

type ScreenshotProps = { job: FleetJob; screenId: string };

function ScreenshotImage({ screenshot }: { screenshot: FleetJob["screenshot"] }) {
  return (
    <img
      src={`/illustrations/${screenshot.file}`}
      width={screenshot.width}
      height={screenshot.height}
      alt={screenshot.alt}
      loading="lazy"
      decoding="async"
    />
  );
}

function ScreenshotPreview({ job, screenId }: ScreenshotProps) {
  const { screenshot } = job;
  const image = <ScreenshotImage screenshot={screenshot} />;
  return (
    <figure className="fleet-screen">
      <button
        className="open-screen"
        type="button"
        aria-haspopup="dialog"
        {...{ commandfor: screenId, command: "show-modal" }}
        aria-label={`Enlarge the ${job.label.toLowerCase()} screenshot`}
      >
        {screenshot.mobile ? (
          <picture>
            <source
              media="(max-width: 32rem)"
              srcSet={`/illustrations/${screenshot.mobile.file}`}
              width={screenshot.mobile.width}
              height={screenshot.mobile.height}
            />
            {image}
          </picture>
        ) : (
          image
        )}
        <span className="expand-icon">
          <Glyph>
            <path d="M14 5h5v5M19 5l-6 6M10 19H5v-5m0 5 6-6" />
          </Glyph>
        </span>
      </button>
      <figcaption>{screenshot.caption}</figcaption>
    </figure>
  );
}

function ScreenshotDialog({ job, screenId }: ScreenshotProps) {
  const { screenshot } = job;
  return (
    <dialog
      id={screenId}
      className={screenshot.mobile ? "full-screen wide-screen" : "full-screen"}
      {...{ closedby: "any" }}
      aria-labelledby={`${screenId}-title`}
    >
      <div className="screen-bar">
        <span id={`${screenId}-title`}>
          {job.label} <span aria-hidden="true">·</span> {screenshot.caption}
        </span>
        <form method="dialog">
          <button type="submit" aria-label="Close screenshot">Close</button>
        </form>
      </div>
      <section
        className="screen-scroll"
        aria-label="Full screenshot, scroll to explore"
        tabIndex={0} // oxlint-disable-line jsx-a11y/no-noninteractive-tabindex -- The overflow region needs a tab stop for keyboard panning.
      >
        <ScreenshotImage screenshot={screenshot} />
      </section>
    </dialog>
  );
}
