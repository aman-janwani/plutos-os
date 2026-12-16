// Small line icons, #56's drawings: a 24px grid, 1.75 stroke. They are
// decoration; the control around each one carries the words.
import React from "react";
import Svg, { Circle, Defs, G, Mask, Path, Rect } from "react-native-svg";
import { color } from "./theme";

type P = { size?: number; color?: string };

function Line({ size = 24, color: c = color.ice, width = 1.75, children }: P & { width?: number; children: React.ReactNode }) {
  return (
    <Svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke={c}
      strokeWidth={width}
      strokeLinecap="round"
      strokeLinejoin="round"
      accessible={false}
      importantForAccessibility="no-hide-descendants"
    >
      {children}
    </Svg>
  );
}

export const IconTasks = (p: P) => (
  <Line {...p}>
    <Path d="M4 6.5h9M4 12h6M4 17.5h9" />
    <Path d="m15.5 12.5 2.2 2.2 4-4.6" />
  </Line>
);
export const IconQuestion = (p: P) => (
  <Line {...p}>
    <Path d="M12 20.5c4.7 0 8.5-3.4 8.5-7.7S16.7 5 12 5 3.5 8.5 3.5 12.8c0 1.7.6 3.2 1.6 4.5L4.5 20.5z" />
    <Path d="M9.8 10.5a2.3 2.3 0 1 1 3.3 2c-.7.4-1.1.9-1.1 1.7M12 17v.01" />
  </Line>
);
export const IconScreen = (p: P) => (
  <Line {...p}>
    <Rect x="3" y="4.5" width="18" height="12.5" rx="2.5" />
    <Path d="M8.5 20.5h7M12 17v3.5" />
  </Line>
);
export const IconSend = (p: P) => (
  <Line {...p} width={2}>
    <Path d="M12 19V5.5M6 11l6-6 6 6" />
  </Line>
);
export const IconStop = ({ size = 24, color: c = color.ice }: P) => (
  <Svg width={size} height={size} viewBox="0 0 24 24" accessible={false} importantForAccessibility="no-hide-descendants">
    <Rect x="6.5" y="6.5" width="11" height="11" rx="2.5" fill={c} />
  </Svg>
);
export const IconRefresh = (p: P) => (
  <Line {...p}>
    <Path d="M19.5 12a7.5 7.5 0 1 1-2.3-5.4M19.5 4.5v4h-4" />
  </Line>
);
export const IconCheck = (p: P) => (
  <Line {...p} width={2.5}>
    <Path d="m5.5 12.5 4.2 4.2 8.8-9.4" />
  </Line>
);
export const IconWarn = (p: P) => (
  <Line {...p}>
    <Path d="M12 4 2.8 19.5h18.4z" />
    <Path d="M12 10v4.5M12 17.2v.01" />
  </Line>
);

/** The Plutos mark: the heart-shaped p, in the brand's ice on rust. */
export function Mark({ size = 28, dim = false }: { size?: number; dim?: boolean }) {
  return (
    <Svg width={size} height={size} viewBox="0 0 100 100" opacity={dim ? 0.45 : 1} accessible={false} importantForAccessibility="no-hide-descendants">
      <Defs>
        <Mask id="plutos-mark-hole" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100">
          <Rect width="100" height="100" fill="#fff" />
          <Path transform="translate(60 45) rotate(-8) scale(1.12)" d="M0 10C-14 0-14-12-6-12-2-12 0-9 0-7 0-9 2-12 6-12 14-12 14 0 0 10Z" fill="#000" />
        </Mask>
      </Defs>
      <Rect width="100" height="100" rx="26" fill={dim ? color.moon : color.rust} />
      <G transform="translate(20 20) scale(.6)">
        <G fill={dim ? color.grey : color.ice} mask="url(#plutos-mark-hole)">
          <Rect x="16" y="13" width="24" height="84" rx="12" />
          <Circle cx="60" cy="45" r="32" />
        </G>
        <Circle cx="92" cy="9" r="7.5" fill={dim ? color.grey : color.haze} />
      </G>
    </Svg>
  );
}
