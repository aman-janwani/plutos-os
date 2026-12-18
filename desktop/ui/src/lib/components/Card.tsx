// A reply or approval card: one root element (a protected surface's
// rectangle for computer control), a where-tag ("on this device" in sky,
// "in the cloud" in red) when agentd named one, a heading that takes
// focus when the card arrives, then its body and buttons. Every string in
// it is agentd's or the shell's text, shown as text nodes only.
//
// A card agentd raised by itself (not an answer to the user) carries the
// shell's own words saying so (`asker`), first in its header and first in
// its accessible name, so it never passes for the answer to the user's ask.
//
// With `clamp`, a heading too long for its box scrolls inside it (and can
// be focused to scroll from the keyboard), fades at the bottom and says
// there is more.
import type { ComponentChildren, RefObject } from "preact";
import { useId, useLayoutEffect, useState } from "preact/hooks";
import type { Where } from "../../gen/Where";

export const WHERE_TAG: Record<Where, string> = {
  device: "on this device",
  cloud: "in the cloud",
};

type Props = {
  kind: string;
  place?: Where | null;
  heading: string;
  headingRef: RefObject<HTMLHeadingElement | null>;
  children?: ComponentChildren;
  actions?: ComponentChildren;
  /** Its buttons take clicks (a new card waits a moment). */
  armed?: boolean;
  /** A press started on this card. */
  onDown?: () => void;
  /** The shell's words for who raised the card, when the user didn't. */
  asker?: string;
  /** The heading has a capped height. */
  clamp?: boolean;
};

export function Card({ kind, place, heading, headingRef, children, actions, armed, onDown, asker, clamp }: Props) {
  const id = useId();
  const askerId = useId();
  const [more, setMore] = useState(false);
  useLayoutEffect(() => {
    const h = headingRef.current;
    if (!clamp || !h) return;
    const check = () => setMore(h.scrollTop + h.clientHeight < h.scrollHeight - 1);
    check();
    h.addEventListener("scroll", check);
    const ro = new ResizeObserver(check);
    ro.observe(h);
    return () => {
      h.removeEventListener("scroll", check);
      ro.disconnect();
    };
  }, [clamp, heading]);
  return (
    <section
      class={asker ? "card pushed" : "card"}
      data-part="card"
      data-pikko-protected=""
      data-kind={kind}
      data-armed={armed ? "true" : "false"}
      aria-labelledby={asker ? `${askerId} ${id}` : id}
      onPointerDown={onDown}
    >
      {(asker || place) && (
        <div class="card-tags">
          {asker && (
            <span class="asker" id={askerId} data-part="asker">
              {asker}
            </span>
          )}
          {place && (
            <span class={`where ${place}`} data-part="where">
              {WHERE_TAG[place]}
            </span>
          )}
        </div>
      )}
      <h2
        class={clamp ? (more ? "card-heading clamped more" : "card-heading clamped") : "card-heading"}
        id={id}
        ref={headingRef}
        tabIndex={clamp && more ? 0 : -1}
        dir="auto"
      >
        {heading}
      </h2>
      {clamp && more && (
        <p class="more-cue" data-part="summary-more" aria-hidden="true">
          more — scroll
        </p>
      )}
      {children}
      {actions && <div class="card-actions">{actions}</div>}
    </section>
  );
}
