// Plutos for Mac: the bar's page, shown in the app's floating panel
// (mac/app; docs/superpowers/specs/2026-12-17-plutos-for-mac-design.md,
// drawings 1 and 2). It talks to the app only through host.ts, with the
// types in gen/mac (mac/app/src/calls.rs). It is the Mac app's alone: the
// Linux shell leaves dist/macbar out (desktop/shell/build.rs).
//
// macOS's Increase Contrast and Reduce Motion reach the page as the media
// features `prefers-contrast: more` and `prefers-reduced-motion: reduce`;
// they set the same attributes the Linux desktop's settings do (hc.css).
import { render } from "preact";
import "../../lib/base.css";
import { startMotion } from "../../lib/motion";
import { Bar } from "./Bar";
import "./macbar.css";

function follow(query: string, attribute: string) {
  const m = window.matchMedia(query);
  const set = () => document.documentElement.toggleAttribute(attribute, m.matches);
  set();
  m.addEventListener("change", set);
}

follow("(prefers-contrast: more)", "data-hc");
follow("(prefers-reduced-motion: reduce)", "data-reduce-motion");
// The bar plays its enter each time the app opens it (Bar.tsx, on `opened`).
startMotion();
const root = document.getElementById("root");
if (root) {
  render(<Bar />, root);
}
