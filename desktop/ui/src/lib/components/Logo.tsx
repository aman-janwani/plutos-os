// The Plutos logo: a lowercase p with a flat shoulder, whose hole is Pluto's
// heart, upright. One colour (the text's). Drawn in a 100x100 box.
//
//   <Logo size={20} />                   resting, as in the menu bar
//   <Logo size={40} play />              writes itself in 1.5 s, once, then holds
//   <Logo size={18} thinking />          writes itself again and again while the assistant works
//   <Logo size={36} wordmark play />     the whole word; the symbol is its "p"
//
// At rest the filled shape shows. While it moves, the same shape shows through
// a mask that one stroke opens: up the stem, then round the bowl. The motion
// is in logo.css; with reduced motion every state shows the finished logo,
// still. The same drawing is brand/plutos-mark.svg: keep them together.
import { h } from "preact";
import { useId } from "preact/hooks";
import "../logo.css";

/** The p: the stem and the bowl, as one shape. */
const SHAPE = "M26 10H54A34 34 0 1 1 38 74V88A10 10 0 0 1 18 88V18A8 8 0 0 1 26 10Z";
/** Pluto's heart, a path around (0, 0); the mask places it in the bowl. */
const HEART = "M0 10C-14 0-14-12-6-12-2-12 0-9 0-7 0-9 2-12 6-12 14-12 14 0 0 10Z";
/** The stroke that opens the shape: a quarter up the stem, the rest round the bowl. */
const STEM = "M28 102V41.5";
const BOWL = "M28 44A26 26 0 1 1 28 45.2";

interface MarkProps {
  size?: number;
  /** Write itself once in 1.5 s, then hold. */
  play?: boolean;
  /** Write itself, beat and let go, over and over, while the assistant works. */
  thinking?: boolean;
  /** A class for the svg (its colour, margins). */
  class?: string;
  /** Spoken name; omitted, the mark is decorative. */
  label?: string;
}

/** Just the p. */
export function LogoMark({ size = 24, play = false, thinking = false, class: cls, label }: MarkProps) {
  const id = `lg${useId().replace(/[^\w-]/g, "")}`;
  const moves = play || thinking;
  const state = play ? " play" : thinking ? " think" : "";
  // Small, the heart is drawn larger, or it closes up.
  const heart = size <= 32 ? 1.8 : 1.5;
  const box = { x: "-10", y: "-10", width: "130", height: "130" };
  return (
    <svg
      class={`logo${state}${cls ? ` ${cls}` : ""}`}
      width={size}
      height={size}
      viewBox="0 0 106 106"
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : "true"}
      focusable="false"
    >
      <defs>
        <mask id={id} maskUnits="userSpaceOnUse" {...box}>
          <rect {...box} fill="#fff" />
          <g transform={`translate(55 46.5) scale(${heart})`}>
            <path class="ht" d={HEART} fill="#000" />
          </g>
        </mask>
        {moves && (
          <>
            <clipPath id={`${id}b`}>
              <path d="M-10 -10H130V130H38V47H-10Z" />
            </clipPath>
            <mask id={`${id}w`} maskUnits="userSpaceOnUse" {...box}>
              <path class="wr wr-stem" d={STEM} pathLength={25} />
              <g clip-path={`url(#${id}b)`}>
                <path class="wr wr-bowl" d={BOWL} pathLength={75} />
              </g>
            </mask>
          </>
        )}
      </defs>
      <g mask={`url(#${id})`} fill="currentColor">
        {thinking && <path class="rest" d={SHAPE} />}
        <g mask={moves ? `url(#${id}w)` : undefined}>
          <path class="shape" d={SHAPE} />
        </g>
      </g>
    </svg>
  );
}

interface Props extends MarkProps {
  /** Show the whole word; the p is its first letter. */
  wordmark?: boolean;
}

/** The logo; with `wordmark`, the whole word, with the p as its first letter. */
export function Logo({ wordmark = false, ...rest }: Props) {
  if (!wordmark) return <LogoMark {...rest} />;
  const size = rest.size ?? 24;
  const state = rest.play ? " play" : rest.thinking ? " think" : "";
  return (
    <span class={`logo-lockup${state}`} role="img" aria-label={rest.label ?? "Plutos"} style={`--logo-size: ${size}px`}>
      <LogoMark {...rest} label={undefined} />
      <span class="logo-word" aria-hidden="true">
        {[..."lutos"].map((c, i) => h("span", { key: i }, c))}
      </span>
    </span>
  );
}
