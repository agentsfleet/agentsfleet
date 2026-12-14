export function OrbitMark({size}: {size: number}) {
  return <svg className="orbit-mark" width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
    <g transform="rotate(-32 12 12)">
      <circle cx="12" cy="12" r="7" fill="currentColor" fillOpacity=".23" stroke="currentColor" strokeWidth="1.6"/>
      <path d="M5.5 9C-12 17 36 17 18.5 9" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round"/>
      <circle cx="21" cy="12" r="2" fill="currentColor"/>
    </g>
  </svg>;
}
