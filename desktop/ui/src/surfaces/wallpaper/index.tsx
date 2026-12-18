// The wallpaper picker (board: Main, design 9.2.1): a panel opened by the
// desktop's Wallpaper icon. It lists the four bundled wallpapers for each
// screen plugged in; a choice for one screen names that screen, and with
// one screen the choice is for every screen. Own photos, slideshows and
// time of day come with Settings (sub-project 4).
//
// The surface covers its screen's free area; everything outside the panel
// is a click catcher that closes it, as Esc does. The host sends
// `wallpaper` when the panel opens and whenever the choice or the screens
// change. A screen's label is outside text: text nodes only.
import { render } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import "../../lib/base.css";
import { startMotion } from "../../lib/motion";
import "./wallpaper.css";
import { call, on } from "../../lib/bridge";
import type { WallpaperScreen } from "../../gen/WallpaperScreen";

/** The bundled wallpapers' names for people. */
const TITLES: Record<string, string> = {
  sunrise: "Sunrise",
  dawn: "Dawn",
  night: "Night",
  monsoon: "Monsoon",
};

function title(name: string): string {
  return TITLES[name] ?? name;
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function Picker() {
  const [choices, setChoices] = useState<string[]>([]);
  const [screens, setScreens] = useState<WallpaperScreen[]>([]);
  const [notice, setNotice] = useState("");
  const panelRef = useRef<HTMLDivElement>(null);
  const focused = useRef(false);
  /** Grows each time the picker opens (it may only have been hidden). */
  const [opens, setOpens] = useState(0);

  useEffect(() => {
    const offs = [
      on("wallpaper", (d) => {
        setChoices(d.choices);
        setScreens(d.screens);
        if (d.opened) {
          focused.current = false;
          setOpens((n) => n + 1);
        }
      }),
    ];
    call({ call: "surface_ready" }).catch(() => undefined);
    const escape = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        void call({ call: "surface_close" }).catch(() => undefined);
      }
    };
    document.addEventListener("keydown", escape);
    return () => {
      offs.forEach((off) => off());
      document.removeEventListener("keydown", escape);
    };
  }, []);

  // Once there is something to choose, the first screen's wallpaper has
  // the keyboard: each time the picker opens, wherever it was left.
  useEffect(() => {
    if (focused.current || screens.length === 0) return;
    const first =
      panelRef.current?.querySelector<HTMLButtonElement>('button.choice[aria-pressed="true"]') ??
      panelRef.current?.querySelector<HTMLButtonElement>("button.choice");
    if (first) {
      first.focus();
      focused.current = true;
    }
  }, [screens, opens]);

  const close = () => void call({ call: "surface_close" }).catch(() => undefined);

  const choose = (screen: WallpaperScreen, name: string, every: boolean) => {
    if (screen.current === name) return;
    const before = screens;
    setNotice("");
    setScreens((ss) =>
      ss.map((s) => (every || s.output === screen.output ? { ...s, current: name } : s)),
    );
    // Refused: it goes back, and the host's words say why.
    call({ call: "wallpaper_set", args: { name, output: every ? null : screen.output } }).catch(
      (e: unknown) => {
        setScreens(before);
        setNotice(message(e));
      },
    );
  };

  // One screen: its choice is for every screen.
  const every = screens.length === 1;

  return (
    <>
      <div
        class="catcher"
        aria-hidden="true"
        onPointerDown={(e) => {
          if (e.target === e.currentTarget) close();
        }}
      />
      <div class="panel" role="dialog" aria-labelledby="wallpaper-title" ref={panelRef}>
        <h1 class="panel-title" id="wallpaper-title">
          Wallpaper
        </h1>
        {screens.map((s, i) => {
          const groupName = every ? "Wallpaper for every screen" : s.label;
          return (
            <section key={s.output} class="screen">
              {!every && (
                <h2 class="screen-title" id={`screen-${i}`} dir="auto">
                  {s.label}
                </h2>
              )}
              <div
                class="choices"
                role="group"
                {...(every ? { "aria-label": groupName } : { "aria-labelledby": `screen-${i}` })}
              >
                {choices.map((name) => (
                  <button
                    key={name}
                    type="button"
                    class="choice"
                    aria-pressed={s.current === name}
                    onClick={() => choose(s, name, every)}
                  >
                    <img class="thumb" src={`thumbs/${encodeURIComponent(name)}.jpg`} alt="" draggable={false} />
                    <span class="choice-name">{title(name)}</span>
                  </button>
                ))}
              </div>
            </section>
          );
        })}
        <p class="notice" role="status">
          {notice}
        </p>
      </div>
    </>
  );
}

// Opens and closes with the host: see lib/motion.ts.
startMotion();
const root = document.getElementById("root");
if (root) render(<Picker />, root);
