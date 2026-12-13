// Small line icons, drawn here so nothing is fetched. 24px grid, 1.75 stroke.
import type { JSX } from "preact";

const p = { width: 24, height: 24, viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", "stroke-width": 1.75, "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": true } as const;

export const IconTasks = (): JSX.Element => (
  <svg {...p}>
    <path d="M4 6.5h9M4 12h6M4 17.5h9" />
    <path d="m15.5 12.5 2.2 2.2 4-4.6" />
  </svg>
);
export const IconQuestion = (): JSX.Element => (
  <svg {...p}>
    <path d="M12 20.5c4.7 0 8.5-3.4 8.5-7.7S16.7 5 12 5 3.5 8.5 3.5 12.8c0 1.7.6 3.2 1.6 4.5L4.5 20.5z" />
    <path d="M9.8 10.5a2.3 2.3 0 1 1 3.3 2c-.7.4-1.1.9-1.1 1.7M12 17v.01" />
  </svg>
);
export const IconScreen = (): JSX.Element => (
  <svg {...p}>
    <rect x="3" y="4.5" width="18" height="12.5" rx="2.5" />
    <path d="M8.5 20.5h7M12 17v3.5" />
  </svg>
);
export const IconSend = (): JSX.Element => (
  <svg {...p} stroke-width={2}>
    <path d="M12 19V5.5M6 11l6-6 6 6" />
  </svg>
);
export const IconStop = (): JSX.Element => (
  <svg {...p} fill="currentColor" stroke="none">
    <rect x="6.5" y="6.5" width="11" height="11" rx="2.5" />
  </svg>
);
export const IconRefresh = (): JSX.Element => (
  <svg {...p}>
    <path d="M19.5 12a7.5 7.5 0 1 1-2.3-5.4M19.5 4.5v4h-4" />
  </svg>
);
export const IconCheck = (): JSX.Element => (
  <svg {...p} stroke-width={2.5}>
    <path d="m5.5 12.5 4.2 4.2 8.8-9.4" />
  </svg>
);
export const IconWarn = (): JSX.Element => (
  <svg {...p}>
    <path d="M12 4 2.8 19.5h18.4z" />
    <path d="M12 10v4.5M12 17.2v.01" />
  </svg>
);

/** The Plutos mark: the heart-shaped p, in the brand's ice on rust. */
export const Mark = ({ size = 28 }: { size?: number }): JSX.Element => (
  <svg width={size} height={size} viewBox="0 0 100 100" aria-hidden="true">
    <rect width="100" height="100" rx="26" fill="#8E3B22" />
    <g transform="translate(20 20) scale(.6)">
      <mask id="plutos-mark-hole">
        <rect width="100" height="100" fill="#fff" />
        <path transform="translate(60 45) rotate(-8) scale(1.12)" d="M0 10C-14 0-14-12-6-12-2-12 0-9 0-7 0-9 2-12 6-12 14-12 14 0 0 10Z" fill="#000" />
      </mask>
      <g fill="#F4E6D2" mask="url(#plutos-mark-hole)">
        <rect x="16" y="13" width="24" height="84" rx="12" />
        <circle cx="60" cy="45" r="32" />
      </g>
      <circle cx="92" cy="9" r="7.5" fill="#8CCBEA" />
    </g>
  </svg>
);
