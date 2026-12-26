type Spark = {
  x: number;
  y: number;
  tailX: number;
  tailY: number;
  color: number;
  brightness: number;
};

const SHOTS = [
  {from: [0.18, 0.89], hit: [0, 0.32], bend: -0.045, delay: 0.02, flight: 0.40, push: [1, 0]},
  {from: [0.42, 0.92], hit: [0.60, 0], bend: 0.09, delay: 0.16, flight: 0.47, push: [0, 1]},
  {from: [0.63, 0.86], hit: [1, 0.55], bend: -0.12, delay: 0.06, flight: 0.49, push: [-1, 0]},
  {from: [0.77, 0.27], hit: [0.34, 1], bend: -0.04, delay: 0.39, flight: 0.42, push: [0, -1]},
] as const;
// not a limit: it only draws a picture
const AFTERGLOW = 0.88;
export const ORBIT_LAUNCH_MS = {fast: 1_750, slow: 2_800} as const;
export const ORBIT_LAUNCH_FRAME_MS = 40;
export const ORBIT_OPENING_SPEED = "slow";
type OrbitLaunchSpeed = keyof typeof ORBIT_LAUNCH_MS;
export type OrbitLaunchFrame = ReturnType<typeof orbitLaunchFrame>;

/** The opening uses fractions of the court interior so it fits either renderer. */
export function orbitLaunchFrame(elapsedMs: number, speed: OrbitLaunchSpeed) {
  const elapsed = elapsedMs / (1000 * (ORBIT_LAUNCH_MS[speed] / ORBIT_LAUNCH_MS.fast));
  const sparks: Spark[] = [];
  const chips: {x: number; y: number; rotation: number; brightness: number}[] = [];
  const hits: {x: number; y: number; color: number; brightness: number}[] = [];
  for (const [color, shot] of SHOTS.entries()) {
    const age = elapsed - shot.delay - shot.flight;
    if (age >= AFTERGLOW) continue;
    if (elapsed < shot.delay) {
      if (shot.delay - elapsed < 0.12) {
        const [x, y] = shot.from;
        sparks.push({x, y, tailX: x, tailY: y + 0.022, color: 0, brightness: 0.65});
      }
      continue;
    }
    if (age < 0) {
      const flight = Math.max(0, 1 + age / shot.flight);
      const head = rocketPosition(shot, flight);
      const tail = rocketPosition(shot, Math.max(0, flight - 0.16));
      sparks.push({...head, tailX: tail.x, tailY: tail.y, color, brightness: 1});
      for (let n = 1; n <= 5; n++) {
        const cinder = rocketPosition(shot, Math.max(0, flight - 0.045 * n));
        const x = cinder.x + (n % 2 === 0 ? 1 : -1) * n * 0.004;
        const y = cinder.y + n * 0.019;
        sparks.push({x, y, tailX: x - 0.009, tailY: y + 0.018, color: 0, brightness: 0.67 - n * 0.09});
      }
      continue;
    }

    addImpact({sparks, chips, hits}, shot, age, color);
  }
  return {sparks, chips, hits};
}

function addImpact({sparks, chips, hits}: OrbitLaunchFrame, shot: typeof SHOTS[number], age: number, color: number): void {
  const [hitX, hitY] = shot.hit;
  const [pushX, pushY] = shot.push;
  const progress = age / AFTERGLOW;
  const glow = 1 - progress;
  hits.push({x: hitX, y: hitY, color, brightness: glow * glow});
  for (let n = 0; n < 17; n++) {
    const tangent = Math.sin(n * 2.4);
    const speed = 0.09 + (n % 5) * 0.045;
    const dx = pushX * speed - pushY * tangent * 0.27;
    const dy = pushY * speed * 1.6 + pushX * tangent * 0.39;
    const tail = Math.max(0, age - 0.13);
    sparks.push({
      x: hitX + dx * age, y: hitY + dy * age + 0.43 * age * age,
      tailX: hitX + dx * tail, tailY: hitY + dy * tail + 0.43 * tail * tail,
      color: n % 4 === 0 ? 0 : color, brightness: glow,
    });
  }
  for (let n = 0; n < 6; n++) {
    const tangent = Math.sin((n + 1) * 2.4);
    const drift = 0.09 + n * 0.021;
    chips.push({
      x: hitX + (pushX * drift - pushY * tangent * 0.14) * age,
      y: hitY + (pushY * drift - 0.19 + pushX * tangent * 0.20) * age + 1.15 * age * age,
      rotation: tangent * (0.5 + age * 14), brightness: glow,
    });
  }
}

function rocketPosition(shot: typeof SHOTS[number], progress: number) {
  const distance = progress * (0.55 + 0.45 * progress);
  const bend = Math.sin(Math.PI * distance) * shot.bend;
  const [startX, startY] = shot.from;
  const [hitX, hitY] = shot.hit;
  return {
    x: startX + (hitX - startX) * distance + bend,
    y: startY + (hitY - startY) * distance + bend * 0.5,
  };
}
