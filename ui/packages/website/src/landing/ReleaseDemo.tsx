import { Button, DisplayLG, DisplayXL } from "@agentsfleet/design-system";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { linkTracking } from "../analytics/link-tracking";
import { Guffy } from "./Guffy";

const scenes = [
  { name: "goal", label: "Preparing 0.115", tone: "idle", duration: 950 },
  { name: "checking", label: "Running release checks", tone: "working", duration: 1150 },
  { name: "failure", label: "CLI reports 0.114", tone: "fail", duration: 1900 },
  { name: "retry", label: "Rebuilding the CLI", tone: "working", duration: 1600 },
  { name: "push", label: "Fix pushed to the release PR", tone: "idle", duration: 1000 },
  { name: "watch", label: "Watching CI checks", tone: "working", duration: 1700 },
  { name: "ci", label: "CI passed", tone: "pass", duration: 1550 },
  { name: "deploy", label: "You deploy 0.115", tone: "idle", duration: 1450 },
  { name: "production", label: "Guffy delegates production checks", tone: "working", duration: 2100 },
  { name: "done", label: "Production healthy · 0.115", tone: "pass", duration: 0 },
] as const;

const RESULT = scenes.length - 1;
const subscribeToHydration = () => () => {};

export function ReleaseDemo({ waitlistUrl }: { waitlistUrl: string }) {
  const [stage, setStage] = useState<number | null>(null);
  const [playing, setPlaying] = useState(false);
  const interactive = useSyncExternalStore(subscribeToHydration, () => true, () => false);
  const started = useRef(false);
  const firstMessage = useRef<HTMLDivElement>(null);
  const scene = scenes[stage ?? 2];
  const finished = stage === RESULT;
  const showResult = stage === null || finished;

  function replay() {
    started.current = true;
    setStage(0);
    setPlaying(true);
  }

  useEffect(() => {
    const target = firstMessage.current;
    if (!("IntersectionObserver" in window) || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const observer = new IntersectionObserver(([entry]) => {
      if (entry.intersectionRatio < 1) return;
      observer.disconnect();
      if (!started.current) replay();
    }, { threshold: 1 });
    observer.observe(target!);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!playing || stage === null || stage === RESULT) return;
    const timer = window.setTimeout(() => setStage(stage + 1), scenes[stage].duration);
    return () => window.clearTimeout(timer);
  }, [playing, stage]);

  function togglePlayback() {
    if (stage === null || finished) replay();
    else setPlaying(!playing);
  }

  return (
    <div className="opening">
      <section className="wrap hero" aria-labelledby="title">
        <DisplayXL id="title">Hand off a task. <br /><em>Come back to results.</em></DisplayXL>
        <p id="who-its-for">AI agents for engineering teams. Work continues after you close the chat.</p>
        <div className="hero-actions">
          <a className="button" href={waitlistUrl} target="_blank" rel="noopener noreferrer"
            {...linkTracking("hero_signup", "hero", "signup")}>
            Start your first agent <span aria-hidden="true">→</span>
          </a>
          <a className="text-link" href="#how-it-works" onClick={replay}>Watch Guffy work <span aria-hidden="true">↓</span></a>
        </div>
      </section>

      <section className="wrap" id="how-it-works" aria-labelledby="demo-heading">
        <div className="task-window" data-stage={stage === null ? undefined : scene.name} data-playing={playing && !finished}>
          <header className="window-head">
            <div className="window-title">
              <DisplayLG id="demo-heading">Release 0.115</DisplayLG>
              <p>Example</p>
            </div>
            {interactive && (
              <Button variant="outline" className="demo-control" type="button" onClick={togglePlayback} aria-controls="release-story">
                {finished ? "Replay" : stage === null ? "Play" : playing ? "Pause" : "Resume"}
              </Button>
            )}
          </header>
          <div className="window-grid" id="release-story">
            <figure className="task-art">
              <img className="work-scene" src="/illustrations/guffy-release.webp" width="1536" height="1024"
                alt="Guffy replaces a failed module at a miniature software release station." fetchPriority="high" />
              <div className="finish-scene" aria-hidden="true"><div className="guffy-result" /></div>
              <figcaption className="scene-status" data-state={scene.tone}>
                <span className="scene-dot" aria-hidden="true" />
                <span>{scene.label}</span>
              </figcaption>
            </figure>

            <div className="demo-chat" aria-label="Example conversation">
              <div className="chat-question" ref={firstMessage}>
                <span className="goal-person" aria-hidden="true"><span className="person-icon" /></span>
                <div><strong>You</strong><p>Get 0.115 ready. Push the fix and watch the rollout.</p></div>
              </div>
              <div className="chat-thread" role="log" aria-label="Guffy’s replies">
                {(stage === null || stage >= 2) && <Reply>The CLI still reports 0.114. I’ll update the version and rebuild.</Reply>}
                {(stage === null || stage >= 6) && <Reply>Fix pushed. CI passed. Ready for you to deploy.</Reply>}
                {(stage === null || stage >= 8) && (
                  <ul className="agent-team" aria-label="Checks delegated by Guffy">
                    <li><Guffy /><strong>Logs agent</strong><span>{showResult ? "Clear" : "Checking"}</span></li>
                    <li><Guffy /><strong>Health agent</strong><span>{showResult ? "Passed" : "Checking"}</span></li>
                  </ul>
                )}
                {showResult && (
                  <>
                    <Reply>Production is healthy. Both agents checked 0.115 after your deploy.</Reply>
                    <a className="demo-signup text-link" href={waitlistUrl} target="_blank" rel="noopener noreferrer"
                      {...linkTracking("release_demo_signup", "release_demo", "signup")}>
                      Sign up for early access <span aria-hidden="true">→</span>
                    </a>
                  </>
                )}
              </div>
            </div>
          </div>
        </div>
      </section>
    </div>
  );
}

function Reply({ children }: { children: string }) {
  return (
    <div className="chat-reply">
      <Guffy />
      <div><strong>Guffy</strong><p>{children}</p></div>
    </div>
  );
}
