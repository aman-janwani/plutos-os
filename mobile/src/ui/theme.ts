// The Heart brand on the phone: the tokens of desktop/ui/src/lib/tokens.css,
// with the phone web app's (#56) dark surfaces. Dark always: this is the app
// people open in bed to check a task.
//
// Rust (#8E3B22) is only ever a fill under ice text, never text or a line on
// a dark surface (1.9:1); light rust and haze carry the accents. Contrast on
// boot black: ice 14.9:1, grey 7.4:1, haze 10.3:1, light rust 6.6:1, bad
// 9.1:1; on moon: ice 11.3:1, grey 5.6:1, haze 7.9:1, light rust 5.0:1, bad
// 6.9:1; boot black on light rust 6.6:1 (a primary button) and on haze
// 10.3:1; ice on rust 6.1:1 (your message). All meet WCAG AA.

export const color = {
  rust: "#8E3B22",
  rustLight: "#C98E62",
  rustDeep: "#6B2A17",
  ice: "#F4E6D2",
  haze: "#8CCBEA",
  moon: "#2E2B33",
  boot: "#16141A",
  /** The tab bar: one step up from boot black. */
  raise: "#1E1C23",
  grey: "#A8A2AF",
  /** Hairlines on dark: ice at 10%. */
  line: "rgba(244, 230, 210, 0.1)",
  lineStrong: "rgba(244, 230, 210, 0.3)",
  bad: "#F0A58A",
  badFill: "rgba(240, 165, 138, 0.12)",
  badLine: "rgba(240, 165, 138, 0.35)",
  hazeFill: "rgba(140, 203, 234, 0.14)",
  cloudFill: "#4A3326",
  cloudText: "#F0C9A6",
  /** Placeholders use grey too: #56's dimmer #8A8492 is 3.8:1 on moon, under AA. */
  placeholder: "#A8A2AF",
} as const;

/** One file per weight (see scripts/fonts.py): React Native picks fonts by name. */
export const font = {
  regular: "Inter-Regular",
  medium: "Inter-Medium",
  semibold: "Inter-SemiBold",
  bold: "Inter-Bold",
  /** Unbounded: the three largest steps only (20px and up) and the code digits. */
  heading: "Unbounded-SemiBold",
  headingMedium: "Unbounded-Medium",
  headingBold: "Unbounded-Bold",
} as const;

/**
 * The Heart type scale (px), with its tracking turned into points. The phone
 * reads body text at 16 like #56 (Heart's 14 is for a desktop at arm's
 * length). Every size grows with the phone's text size setting.
 */
const track = (px: number, em: number) => Math.round(px * em * 100) / 100;
export const type = {
  caption: { fontSize: 12, lineHeight: 16, letterSpacing: track(12, 0.01) },
  footnote: { fontSize: 13, lineHeight: 18, letterSpacing: track(13, -0.003) },
  small: { fontSize: 14, lineHeight: 20, letterSpacing: track(14, -0.006) },
  body: { fontSize: 16, lineHeight: 23, letterSpacing: track(16, -0.008) },
  headline: { fontSize: 17, lineHeight: 22, letterSpacing: track(17, -0.013) },
  title: { fontSize: 20, lineHeight: 25, letterSpacing: track(20, -0.017) },
  bootTitle: { fontSize: 26, lineHeight: 31, letterSpacing: track(26, -0.025) },
  largeTitle: { fontSize: 28, lineHeight: 34, letterSpacing: track(28, -0.021) },
  display: { fontSize: 34, lineHeight: 40, letterSpacing: track(34, -0.022) },
} as const;

export const radius = {
  small: 12,
  field: 14,
  button: 16,
  card: 22,
  composer: 24,
  pill: 999,
} as const;

export const space = {
  xs: 4,
  s: 8,
  m: 12,
  l: 16,
  xl: 22,
  xxl: 28,
} as const;

/** Motion, from the tokens: fast for presses, base for things arriving, a slow breath for working dots. */
export const motion = {
  fast: 120,
  base: 200,
  slow: 280,
  loop: 1400,
} as const;

/** The smallest a control is drawn, so a thumb can hit it (Apple's 44, Android's 48). */
export const TOUCH = 48;
