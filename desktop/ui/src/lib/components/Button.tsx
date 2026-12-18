// A card's button: plain, or `primary` (blue, the one thing to do). While
// `busy` it stays focusable and readable but does nothing (aria-disabled,
// not the disabled attribute, so the keyboard isn't thrown off it).
import type { ButtonHTMLAttributes, ComponentChildren, Ref } from "preact";

type Props = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "type" | "ref" | "disabled"> & {
  primary?: boolean;
  busy?: boolean;
  /** It sends the form it is in, as Enter in a field does. */
  submit?: boolean;
  btnRef?: Ref<HTMLButtonElement>;
  children?: ComponentChildren;
};

export function Button({ primary, busy, submit, btnRef, class: cls, onClick, children, ...rest }: Props) {
  const classes = ["btn", primary ? "go" : "", cls ? String(cls) : ""].filter(Boolean).join(" ");
  return (
    <button
      type={submit ? "submit" : "button"}
      ref={btnRef}
      class={classes}
      aria-disabled={busy ? "true" : undefined}
      onClick={(e) => {
        if (busy) {
          e.preventDefault();
          return;
        }
        onClick?.(e);
      }}
      {...rest}
    >
      {children}
    </button>
  );
}
