"use client";

import { useId, useState } from "react";

const guffy = {src: "/guffy.webp", alt: "Guffy, the bird in a headset"};

export function WatchSky({variant}: {variant: "account" | "fleet" | "summary"}) {
  const [replay, setReplay] = useState(0);
  return <div className="watch-sky" data-slot="watch-sky" data-variant={variant}>
    <Horizon />
    {variant === "summary" ? <span className="watch-title">Summary</span> :
      <div className="flight">
        <div key={replay} className="flight-art">
          <img src={guffy.src} alt={guffy.alt} width={340} height={340} />
        </div>
        {variant === "fleet" && <button type="button" aria-label="Replay Guffy’s flight" onClick={() => setReplay(replay + 1)} />}
      </div>}
  </div>;
}

function Horizon() {
  const prefix = useId();
  return (
    <div className="horizon" aria-hidden="true">
      <span className="moon"></span>
      <svg viewBox="0 0 1200 360" width="100%" height="100%" preserveAspectRatio="none">
        <defs>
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
          <linearGradient id={`${prefix}-snow`} x2="0" y2="1"><stop stopColor="var(--snow)"/><stop offset="1" stopColor="var(--ridge)"/></linearGradient>
          <linearGradient id={`${prefix}-near`} x2="0" y2="1"><stop stopColor="var(--pine)"/><stop offset=".86" stopColor="var(--surface)"/></linearGradient>
        </defs>
        <rect className="starlight" width="100%" height="68%" fill={`url(#${prefix}-stars)`}/>
        <g className="starlight" fill="#fff9df">
          <use href={`#${prefix}-glint`} x="338" y="64"/><use href={`#${prefix}-glint`} x="767" y="101"/><use href={`#${prefix}-glint`} x="1104" y="63"/>
          <use href={`#${prefix}-glint`} x="467" y="153"/><use href={`#${prefix}-glint`} x="128" y="118"/>
        </g>
        <path className="clouds" fill="var(--snow)" opacity=".42" d="M-15 128q86-9 124 1l44 3H-15ZM310 153l72-4 26-4 50 4 78 5ZM734 177l48-4 55-8 86 5 56 7ZM931 118l28-2 56-7 77 9Z"/>
        <path fill="var(--far)" d="M0 210 99 160 120 163 161 141 232 194 268 191 370 222 454 188 484 193 536 163 669 222 759 175 810 196 904 137 982 184 1090 144 1200 180V360H0Z"/>
        <path fill="var(--ridge)" d="M0 155 95 196 164 181 178 187 240 121 275 158 286 157 346 223 363 207 404 226 455 223 549 260 666 250 730 217 769 210 818 167 832 170 843 154 911 220 948 194 995 191 1074 127 1096 141 1110 137 1200 187V360H0Z"/>
        <path fill={`url(#${prefix}-snow)`} opacity=".9" d="M240 121 178 187 223 158 214 175 247 145 274 181 265 161 287 177 275 158ZM843 154 832 170 818 167 769 210 820 183 807 200 841 177 851 189 847 174 884 195ZM1074 127 995 191 1055 160 1041 177 1075 151 1097 175 1088 154 1148 171 1110 137 1096 141Z"/>
        <path fill="var(--mid)" d="M0 179 43 186 68 177 173 207 224 196 279 228 340 219 394 245 492 268 677 278 813 242 865 223 900 226 958 199 990 215 1027 211 1121 173 1153 186 1200 172V360H0Z"/>
        <g fill="var(--pine)">
          <use href={`#${prefix}-grove`} transform="translate(65 181) scale(.84)"/><use href={`#${prefix}-grove`} transform="translate(125 200) scale(.58)"/>
          <use href={`#${prefix}-grove`} transform="translate(269 232) scale(.46)"/><use href={`#${prefix}-grove`} transform="translate(1016 200) scale(.72)"/>
          <use href={`#${prefix}-grove`} transform="translate(1070 184) scale(.67)"/><use href={`#${prefix}-grove`} transform="translate(1111 177) scale(.52)"/>
          <g transform="translate(968 160)">
            <path d="M-14 60-10 24H10L14 60ZM-17 22H17V26H-17ZM-12 9H12V22H-12ZM-17 9 0 0 17 9Z"/>
            <path stroke="var(--pine)" strokeWidth="2" d="M0 2V-14"/>
            <path fill="#ffdb91" d="M-10 11h5v8h-5zM-3 11h6v8h-6zM5 11h5v8H5z"/>
            <circle className="beacon" cy="-14" r="2.5" fill="#ffba71"/>
          </g>
        </g>
        <path fill={`url(#${prefix}-near)`} d="M0 211Q130 212 243 246T533 285L627 290Q758 276 859 243T997 216L1200 189V360H0Z"/>
        <g fill="var(--surface)">
          <path d="M0 235Q112 247 218 289T506 306L652 317Q817 310 916 282T1200 213V360H0Z"/>
          <use href={`#${prefix}-grove`} transform="translate(-23 115) scale(2.15)"/><use href={`#${prefix}-grove`} transform="translate(92 184) scale(1.26)"/>
          <use href={`#${prefix}-grove`} transform="translate(167 233) scale(.91)"/><use href={`#${prefix}-grove`} transform="translate(222 265) scale(.66)"/>
          <use href={`#${prefix}-grove`} transform="translate(930 242) scale(.68)"/><use href={`#${prefix}-grove`} transform="translate(967 225) scale(.91)"/>
          <use href={`#${prefix}-grove`} transform="translate(1012 187) scale(1.24)"/><use href={`#${prefix}-grove`} transform="translate(1090 125) scale(1.95)"/>
        </g>
      </svg>
    </div>
  );
}
