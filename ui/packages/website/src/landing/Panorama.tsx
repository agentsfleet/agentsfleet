import { useId } from "react";

// A single coordinate system keeps the lookout, tree line and reflections aligned.
export function Panorama() {
  const prefix = useId();
  return (
    <svg className="panorama" viewBox="0 0 1000 600" preserveAspectRatio="none" aria-hidden="true">
      <LandscapeDefs prefix={prefix} />
      <Sky prefix={prefix} />
      <Shore prefix={prefix} />
      <Lake prefix={prefix} />
    </svg>
  );
}

function LandscapeDefs({ prefix }: { prefix: string }) {
  return (
    <defs>
      {/* Shared Night Watch constellations and evergreens. */}
      <pattern id={`${prefix}-stars`} patternUnits="userSpaceOnUse" width="307" height="167" fill="#efffff">
        <circle cx="15" cy="68" r="1"/><circle cx="180" cy="58" r=".9"/><circle cx="101" cy="21" r="1.2"/>
        <circle cx="275" cy="127" r="1"/><circle cx="208" cy="153" r="1.1"/><circle cx="87" cy="125" r=".8"/>
        <path opacity=".55" d="M31 96h1v1h-1zM202 86h2v1h-2zM264 25h1v2h-1zM73 46h1v1h-1zM50 136h1v1h-1zM165 117h2v1h-2z"/>
      </pattern>
      <path id={`${prefix}-glint`} d="M0-6 1-1 5 0 1 1 0 6-1 1-5 0-1-1Z"/>
      <path id={`${prefix}-fir`} d="M0 0-5 15-2 14-9 26-5 25-13 39-8 37-16 51-9 49-19 67-11 64-23 83-12 80-25 100H25L14 81 22 84 11 65 18 67 9 50 16 52 7 37 12 39 5 25 9 27 2 14 5 15Z"/>
      <g id={`${prefix}-grove`}>
        <use href={`#${prefix}-fir`} transform="translate(0 12) scale(.52)"/><use href={`#${prefix}-fir`} transform="translate(11 25) scale(.34)"/>
        <use href={`#${prefix}-fir`} transform="translate(20 0) scale(.65)"/><use href={`#${prefix}-fir`} transform="translate(34 18) scale(.47)"/>
        <use href={`#${prefix}-fir`} transform="translate(44 27) scale(.37)"/><use href={`#${prefix}-fir`} transform="translate(53 14) scale(.51)"/>
      </g>
      <linearGradient id={`${prefix}-snow`} x2="0" y2="1">
        <stop stopColor="var(--snow)"/><stop offset="1" stopColor="var(--ridge)"/>
      </linearGradient>
      <linearGradient id={`${prefix}-lake`} x2="0" y2="1">
        <stop stopColor="var(--reflection)"/><stop offset=".8" stopColor="var(--paper)"/>
      </linearGradient>
      <linearGradient id={`${prefix}-foot`} x2="0" y2="1">
        <stop stopColor="var(--pine)"/><stop offset=".92" stopColor="var(--paper)"/>
      </linearGradient>
      <linearGradient id={`${prefix}-beam`}>
        <stop stopColor="#ffe1a0" stopOpacity="0"/><stop offset="1" stopColor="#ffe1a0" stopOpacity=".37"/>
      </linearGradient>
      <linearGradient id={`${prefix}-curtain`} x2=".18" y2="1">
        <stop stopColor="#64ecce" stopOpacity="0"/><stop offset=".67" stopColor="#64ecce" stopOpacity=".1"/>
        <stop offset="1" stopColor="#8affdc" stopOpacity=".58"/>
      </linearGradient>
      <radialGradient id={`${prefix}-lamp`}>
        <stop stopColor="#ffdf93" stopOpacity=".85"/><stop offset="1" stopColor="#ffad32" stopOpacity="0"/>
      </radialGradient>
      <filter id={`${prefix}-soft`}><feGaussianBlur stdDeviation="8"/></filter>

    </defs>
  );
}

function Sky({ prefix }: { prefix: string }) {
  return (
    <>
      <g className="starlight">
        <g filter={`url(#${prefix}-soft)`}>
          <path fill={`url(#${prefix}-curtain)`} d="M270 270Q434 251 548 170T757 108Q865 120 1000 23V0H270Z"/>
          <path fill={`url(#${prefix}-curtain)`} opacity=".7" d="M352 260Q538 198 618 185Q913 170 1000 79V0H352Z"/>
        </g>
        <path stroke="var(--snow)" strokeWidth="1.2" opacity=".72" d="m796 105 48-27m-441 1 27-15" />
        <rect width="100%" height="58%" fill={`url(#${prefix}-stars)`}/>
        <g fill="#fff9df" className="glints">
          <use href={`#${prefix}-glint`} x="350" y="187"/><use href={`#${prefix}-glint`} x="589" y="88"/>
          <use href={`#${prefix}-glint`} x="764" y="177"/><use href={`#${prefix}-glint`} x="887" y="134"/>
          <use href={`#${prefix}-glint`} x="486" y="229"/><use href={`#${prefix}-glint`} x="656" y="43"/>
        </g>
      </g>
      <path className="clouds" fill="var(--snow)" opacity=".37"
        d="M237 281l54-7 19-5 41 9 85 4ZM366 225l42-5 15-6 26 5 36 5ZM720 241l54-6 23-9 69 10 47 6ZM830 199l34-5 29-9 41 10 63 5Z"/>
    </>
  );
}

function Shore({ prefix }: { prefix: string }) {
  return (
    <>
      {/* Ice and rock on the far shore. */}
      <path fill="var(--far)" d="M0 352 252 272 300 291 344 267 452 352 537 302 555 305 594 269 683 323 727 310 754 324 853 242 925 291 964 275 1000 294V490H0Z"/>
      <path fill="var(--ridge)" d="M0 393 291 292 364 340 431 263 463 294 478 291 559 371 596 347 674 390 724 338 740 331 797 259 825 290 840 285 876 321 975 258 1000 292V492H0Z"/>
      <path fill={`url(#${prefix}-snow)`} d="M364 340 431 263 463 294 478 291 526 339 478 311 488 330 450 302 465 331 433 286 411 312 416 296ZM724 338 740 331 797 259 825 290 840 285 876 321 838 302 846 320 814 296 819 319 797 280 771 318 776 300ZM924 290 975 258 1000 292 979 277 981 292 971 272Z"/>
      <path fill="var(--mid)" d="M0 308 289 383 320 374 346 386 425 346 529 404 583 398 655 414 769 354 810 363 909 309 940 326 1000 319V485H0Z"/>
      <g fill="var(--pine)">
        <use href={`#${prefix}-grove`} transform="translate(326 335) scale(.85)"/>
        <use href={`#${prefix}-grove`} transform="translate(372 371) scale(.65)"/>
        <use href={`#${prefix}-grove`} transform="translate(411 382) scale(.55)"/>
        <use href={`#${prefix}-grove`} transform="translate(450 400) scale(.35)"/>
        <use href={`#${prefix}-grove`} transform="translate(762 380) scale(.48)"/>
        <use href={`#${prefix}-grove`} transform="translate(797 355) scale(.72)"/>
        <use href={`#${prefix}-grove`} transform="translate(890 314) scale(.82)"/>
        <path d="M0 301 336 361Q390 400 462 413L593 457H697Q730 427 769 407L838 369 880 350 1000 318V482H0Z"/>
        <g transform="translate(864 301)">
          <path fill={`url(#${prefix}-beam)`} d="M-7 11-117-10V26L-7 20Z"/>
          <path d="M-14 69-10 24H10L14 68ZM-17 22H17V26H-17ZM-12 9H12V22H-12ZM-17 9 0 0 17 9Z"/>
          <path stroke="var(--pine)" strokeWidth="2" d="M0 2V-14"/>
          <path fill="#ffdb91" d="M-10 11h5v8h-5zM-3 11h6v8h-6zM5 11h5v8H5z"/>
          <circle cy="15" r="25" fill={`url(#${prefix}-lamp)`} opacity=".6"/>
          <circle className="beacon" cy="-14" r="2.5" fill="#ffba71"/>
        </g>
      </g>
    </>
  );
}

function Lake({ prefix }: { prefix: string }) {
  return (
    <>
      {/* The water breaks up the reflection below the valley. */}
      <path fill={`url(#${prefix}-lake)`} d="M236 459H940V600H236Z"/>
      <g fill="var(--haze)">
        <path opacity=".44" d="M508 459H789L667 463ZM558 469H652L574 471ZM629 475H730L704 477ZM558 484H680L583 486ZM610 503H708L667 505Z"/>
        <path opacity=".23" d="M641 466H748L663 467ZM538 476H607L598 478ZM604 494H740L692 496ZM553 514H636L607 517ZM633 531H745L682 533Z"/>
      </g>
      <path fill={`url(#${prefix}-foot)`} d="M0 304 332 399Q428 455 542 478L472 485 584 511 637 574 797 511 716 493 837 464 777 459 844 430 1000 350V600H0Z"/>
      <g fill="var(--trees)">
        <path d="M0 380 282 397 372 428 434 465 513 514 556 537Q658 564 776 519L833 477 874 454 907 413 980 359 1000 352V600H0Z"/>
        <use href={`#${prefix}-grove`} transform="translate(305 336) scale(2.35)"/>
        <use href={`#${prefix}-grove`} transform="translate(430 424) scale(1.55)"/>
        <use href={`#${prefix}-grove`} transform="translate(508 490) scale(.88)"/>
        <use href={`#${prefix}-grove`} transform="translate(777 464) scale(.95)"/>
        <use href={`#${prefix}-grove`} transform="translate(827 402) scale(1.46)"/>
        <use href={`#${prefix}-grove`} transform="translate(900 283) scale(2.62)"/>
      </g>
    </>
  );
}
