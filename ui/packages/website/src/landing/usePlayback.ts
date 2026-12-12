import type { RefObject } from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { DECISION, DONE, SCENES } from "./release-story";

export function usePlayback() {
  const [frame, setFrame] = useState<{ step: number | null }>({ step: null });
  const { step } = frame;
  const [playing, setPlaying] = useState(false);
  const [checks, setChecks] = useState(0);
  const started = useRef(false);
  const remaining = useRef({ ms: 0 });

  const show = useCallback((index: number) => {
    started.current = true;
    remaining.current = { ms: SCENES[index].duration };
    setFrame({ step: index });
    setPlaying(remaining.current.ms > 0);
  }, []);

  function replay() {
    setChecks(0);
    show(0);
  }

  const { panel, firstMessage } = useVisibility(started, show, setPlaying);

  useEffect(() => {
    if (!playing || frame.step === null) return;
    const index = frame.step;
    const clock = remaining.current;
    const start = performance.now();
    const timer = window.setTimeout(() => show(index > DONE ? DONE : index + 1), clock.ms);
    return () => {
      window.clearTimeout(timer);
      // Only save elapsed time for a pause, never debit the following frame.
      clock.ms = Math.max(0, clock.ms - (performance.now() - start));
    };
  }, [frame, playing, show]);

  const stopped = step === null || step === DECISION || step === DONE;
  function togglePlayback() {
    if (stopped) replay();
    else setPlaying(!playing);
  }

  function approveOrCheck() {
    if (step === DONE) setChecks(count => count + 1);
    show(step === DONE ? DONE + 1 : DECISION + 1);
  }

  const control = step === null ? "Play" : stopped ? "Replay" : playing ? "Pause" : "Resume";
  return { panel, firstMessage, step, playing, control, checks, togglePlayback, replay, approveOrCheck };
}

function useVisibility(started: RefObject<boolean>, show: (index: number) => void, setPlaying: (active: boolean) => void) {
  const [firstMessage, setFirstMessage] = useState<HTMLDivElement | null>(null);
  const [panel, setPanel] = useState<HTMLDivElement | null>(null);

  useEffect(() => {
    const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
    const onMotion = () => { if (motion.matches) setPlaying(false); };
    const onVisibility = () => { if (document.hidden) setPlaying(false); };
    document.addEventListener("visibilitychange", onVisibility);
    motion.addEventListener("change", onMotion);

    let observer: IntersectionObserver | undefined;
    if ("IntersectionObserver" in window && firstMessage && panel) {
      observer = new IntersectionObserver(entries => {
        for (const entry of entries) {
          if (entry.target === panel) {
            if (!entry.isIntersecting) setPlaying(false);
          } else if (!started.current && !motion.matches && entry.intersectionRatio >= 0.98) {
            show(0);
          }
        }
      }, { threshold: [0, 0.98] });
      observer.observe(firstMessage);
      observer.observe(panel);
    }
    return () => {
      observer?.disconnect();
      motion.removeEventListener("change", onMotion);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [show, started, setPlaying, firstMessage, panel]);

  return { panel: setPanel, firstMessage: setFirstMessage };
}
