import { SIGNUP_LABEL } from "../lib/marketing-copy";
import type { ReactNode } from "react";
import { Button, DisplayLG } from "@agentsfleet/design-system";
import { ArrowRightIcon } from "@phosphor-icons/react/dist/ssr/ArrowRight";
import { GitBranchIcon } from "@phosphor-icons/react/dist/ssr/GitBranch";
import { UserIcon } from "@phosphor-icons/react/dist/ssr/User";
import { useId } from "react";
import { linkTracking } from "../analytics/link-tracking";
import { Agent, Guffy, TEAM, useMotionSheets } from "./Guffy";
import { Hero } from "./Hero";
import { Integrations } from "./Integrations";
import { useInteractive } from "./use-interactive";
import { DECISION, DONE, LATER, SCENES } from "./release-story";
import { usePlayback } from "./usePlayback";

type Playback = ReturnType<typeof usePlayback>;
type Speaker = "Guffy" | "You" | typeof TEAM[number];

const ROUTES = [
  "M240 1 V6 Q240 22 224 22 H97 Q79 22 79 38 V56",
  "M240 1 V56",
  "M240 1 V6 Q240 22 256 22 H383 Q401 22 401 38 V56",
];

export function ReleaseDemo({ waitlistUrl }: { waitlistUrl: string }) {
  const player = usePlayback();
  const { step, panel, playing, replay, control, togglePlayback } = player;
  const interactive = useInteractive();
  const story = useId();
  const heading = useId();
  const motion = useMotionSheets(step !== null);

  return (
    <div className={motion}>
      <Hero waitlistUrl={waitlistUrl} replay={replay} />
      <Integrations />
      <section className="wrap" id="how-it-works" aria-labelledby={heading}>
        <div className="demo-intro">
          <DisplayLG>See Guffy’s team in action.</DisplayLG>
          <p>Follow a release from the first fix to the first alert. You decide when to deploy the patch.</p>
        </div>
        <div ref={panel} className="task-window" data-stage={step === null ? undefined : SCENES[step].name} data-playing={playing}>
          <header className="window-head">
            <GitBranchIcon aria-hidden="true" />
            <h3 id={heading}>Release 0.115</h3>
            <p>Demo</p>
            {interactive && (
              <Button variant="outline" className="demo-control" type="button" onClick={togglePlayback} aria-controls={story}>
                {control}
              </Button>
            )}
          </header>
          <div className="window-grid" id={story}>
            <Conversation player={player} waitlistUrl={waitlistUrl} />
            <Station step={step ?? DONE} />
          </div>
        </div>
      </section>
    </div>
  );
}

function Reply({ speaker, pending = false, children }: { speaker: Speaker; pending?: boolean; children: ReactNode }) {
  return (
    <div className={speaker === "You" ? "chat-deploy" : "chat-reply"} data-pending={pending}>
      {speaker === "You" ? <UserIcon aria-hidden="true" /> : speaker === "Guffy" ? <Guffy /> : <Agent role={speaker} />}
      <div><strong>{speaker}</strong>{children}</div>
    </div>
  );
}

function Conversation({ player, waitlistUrl }: { player: Playback; waitlistUrl: string }) {
  const { firstMessage, step } = player;
  const index = step ?? DONE;
  return (
    <div className="demo-chat">
      <div className="chat-question" ref={firstMessage}>
        <UserIcon aria-hidden="true" />
        <div><strong>You</strong><p>Get 0.115 ready. Watch exports after I deploy.</p></div>
      </div>
      <div className="chat-thread" role="log" aria-label="Release example">
        <div className="act still" aria-hidden={step !== null}>
          <Reply speaker="Guffy"><p>Fix pushed. CI passed. You deployed 0.115.</p></Reply>
          <Reply speaker="Watch"><p>The first check passed. Five minutes later, large exports timed out.</p></Reply>
          <Reply speaker="Guffy"><p>Build pushed a patch. Test verified it. You deployed. Watch confirmed recovery and scheduled the next check.</p></Reply>
        </div>
        <div className="act first" aria-hidden={index >= LATER}>
          <Reply speaker="Guffy" pending={index < 2}>
            <p>The CLI still says 0.114. Build, update it and push the fix.</p>
            <code className="version-change" data-pending={index < 3}>
              <del>− 0.114</del><ins>+ 0.115</ins>
            </code>
            <p data-pending={index < 5}>Fix pushed. CI passed. Ready to deploy.</p>
          </Reply>
          <Reply speaker="You" pending={index < 6}><p>Deployed 0.115.</p></Reply>
          <Reply speaker="Guffy" pending={index < 7}>
            <p>Watch, check exports every five minutes.</p>
            <p data-pending={index < 8}>First check passed. I’ll keep watching.</p>
          </Reply>
        </div>
        <div className="act second" aria-hidden={step === null || index < LATER}>
          <p className="jump">5 min later</p>
          <Reply speaker="Watch" pending={index < 10}><p>Large exports are timing out.</p></Reply>
          <Reply speaker="Guffy" pending={index < 11}><p>Build, split the export into batches. Test, retry the same file.</p></Reply>
          <Reply speaker="Test" pending={index < 13}><p>Patch pushed. 50,000 rows in 4.2s. CI passed.</p></Reply>
          <Decision player={player} />
        </div>
      </div>
      <a className="demo-signup" href={waitlistUrl} target="_blank" rel="noopener noreferrer"
        {...linkTracking("release_demo_signup", "release_demo", "signup")}>
        {SIGNUP_LABEL} <ArrowRightIcon aria-hidden="true" />
      </a>
    </div>
  );
}

function Decision({ player }: { player: Playback }) {
  const { step, checks, approveOrCheck } = player;
  const canDeploy = step === DECISION;
  const canCheck = step === DONE;
  const checking = step !== null && step > DECISION;
  const recovery = checks ? "Still healthy after " + checks * 5 + " min." : "Exports healthy again.";
  return (
    <div className="choice">
      {checking && (
        <span className="outcome">
          {step === DECISION + 1 ? "You deployed the patch." : step > DONE ? "Watch is checking exports…" : recovery}
        </span>
      )}
      {(canDeploy || checking) && (
        <Button type="button" className="deploy" aria-disabled={!canDeploy && !canCheck}
          onClick={canDeploy || canCheck ? approveOrCheck : undefined}>
          {canDeploy ? <>Deploy patch in demo <span aria-hidden="true">→</span></> : "Check again"}
        </Button>
      )}
    </div>
  );
}

function Station({ step }: { step: number }) {
  const scene = SCENES[step];
  return (
    <figure className="task-art">
      <figcaption className="scene-status" data-state={scene.tone}>
        <span className="scene-dot" aria-hidden="true" />
        <output>{scene.label}</output>
      </figcaption>
      <div className="work-scene" aria-hidden="true"><Guffy /><div className="lead-tag">Guffy</div></div>
      <svg fill="none" viewBox="0 0 480 58" preserveAspectRatio="none" className="routes" aria-hidden="true">
        {ROUTES.map((d, i) => (
          <g key={d} data-state={scene.agents[i].state}>
            <path d={d} /><path className="signal" pathLength="100" d={d} />
          </g>
        ))}
      </svg>
      <ul className="agent-team" aria-label="Agents coordinated by Guffy">
        {TEAM.map((role, i) => (
          <li key={role} data-state={scene.agents[i].state}>
            <Agent role={role} /><strong>{role}</strong><span>{scene.agents[i].text}</span>
          </li>
        ))}
      </ul>
    </figure>
  );
}
