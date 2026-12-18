// Appearance: light or dark (or automatic), the accent colour, text size, the
// wallpaper (a bundled picture, one of your photos, a slideshow of your photos,
// or pictures that follow the sun), desktop icons, and theme files.
//
// Everything here is a plain setting through the host (`usePref`) except the
// photo and theme calls, which open the host's own dialogs: the page never
// names a file, only the host-issued names of kept photos. The controls shown
// follow the wallpaper mode: a picture shows the four bundled ones, a photo
// shows your photos, a slideshow shows the minutes and your photos, and
// "through the day" shows none. The lock screen's clock style row is built but
// hidden until the lock screen reads the setting (LOCK_OPTIONS in pages.ts).
import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import { appCall } from "../../../lib/appbridge";
import { usePref } from "../../../lib/prefs";
import { LOCK_OPTIONS } from "../pages";
import "./appearance.css";

const words = (e: unknown): string => (e instanceof Error ? e.message : String(e));

const SCHEMES: { value: string; label: string; note: string }[] = [
  { value: "light", label: "Light", note: "Always light" },
  { value: "dark", label: "Dark", note: "Always dark" },
  { value: "auto", label: "Automatic", note: "Dark from sunset to sunrise" },
  { value: "follow", label: "Leave it as it is", note: "Keep whatever is set now" },
];

/** The ten accent colours and how they look. */
export const ACCENTS: { value: string; label: string; color: string }[] = [
  { value: "blue", label: "Blue", color: "#3584e4" },
  { value: "teal", label: "Teal", color: "#2190a4" },
  { value: "green", label: "Green", color: "#3a944a" },
  { value: "yellow", label: "Yellow", color: "#c88800" },
  { value: "orange", label: "Orange", color: "#ed5b00" },
  { value: "red", label: "Red", color: "#e62d42" },
  { value: "pink", label: "Pink", color: "#d56199" },
  { value: "purple", label: "Purple", color: "#9141ac" },
  { value: "slate", label: "Slate", color: "#6f8396" },
  { value: "brown", label: "Brown", color: "#986a44" },
];

/** The text sizes the slider steps through (1 is the normal size). */
export const TEXT_STEPS = [0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2];

const BUNDLED = [
  { value: "sunrise", label: "Sunrise" },
  { value: "dawn", label: "Dawn" },
  { value: "monsoon", label: "Monsoon" },
  { value: "night", label: "Night" },
];

const MODES: { value: string; label: string }[] = [
  { value: "bundled", label: "A picture" },
  { value: "photo", label: "My photo" },
  { value: "slideshow", label: "Slideshow" },
  { value: "time-of-day", label: "Through the day" },
];

const MINUTES = [5, 10, 15, 30, 60, 180, 360, 1440];

const minutesLabel = (m: number): string =>
  m === 1440 ? "Every day" : m >= 60 && m % 60 === 0 ? `Every ${m / 60} hour${m === 60 ? "" : "s"}` : `Every ${m} minutes`;

const photoUrl = (name: string): string => `pikko://app/settings/wallpaper/photo/${name}`;
const bundledUrl = (name: string): string => `pikko://app/settings/wallpaper/bundled/${name}.jpg`;

/** The size at step `i` (1, the normal size, for a step that isn't there). */
const sizeAt = (i: number): number => TEXT_STEPS[i] ?? 1;

/** The step nearest to `v`. */
export function nearestStep(v: number): number {
  let best = 0;
  for (let i = 1; i < TEXT_STEPS.length; i++) {
    if (Math.abs(sizeAt(i) - v) < Math.abs(sizeAt(best) - v)) best = i;
  }
  return best;
}

type Pref<T extends boolean | number | string> = ReturnType<typeof usePref<T>>;

function Err({ pref }: { pref: { error: string | null } }) {
  return pref.error ? (
    <span class="appearance-error" role="alert">
      {pref.error}
    </span>
  ) : null;
}

/** A radio group of buttons; arrows move the choice, only the chosen one is a tab stop. */
function Radios({
  label,
  options,
  value,
  onPick,
  className,
}: {
  label: string;
  options: { value: string; label: string; note?: string; color?: string; image?: string }[];
  value: string | undefined;
  onPick: (v: string) => void;
  className: string;
}) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const index = Math.max(
    0,
    options.findIndex((o) => o.value === value),
  );
  const move = (e: KeyboardEvent, i: number) => {
    const forward = e.key === "ArrowRight" || e.key === "ArrowDown";
    const back = e.key === "ArrowLeft" || e.key === "ArrowUp";
    if (!forward && !back) return;
    e.preventDefault();
    const next = (i + (forward ? 1 : options.length - 1)) % options.length;
    refs.current[next]?.focus();
    const picked = options[next];
    if (picked) onPick(picked.value);
  };
  return (
    <div class={className} role="radiogroup" aria-label={label}>
      {options.map((o, i) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={o.value === value}
          aria-label={o.label}
          tabIndex={i === index ? 0 : -1}
          ref={(el) => {
            refs.current[i] = el;
          }}
          class="appearance-choice"
          disabled={value === undefined}
          onClick={() => onPick(o.value)}
          onKeyDown={(e) => move(e, i)}
        >
          {o.color ? <span class="appearance-dot" style={{ background: o.color }} aria-hidden="true" /> : null}
          {o.image ? <img class="appearance-thumb" src={o.image} alt="" /> : null}
          <span class="appearance-choice-label">{o.label}</span>
          {o.note ? <span class="appearance-choice-note">{o.note}</span> : null}
        </button>
      ))}
    </div>
  );
}

function Switch({ id, label, pref }: { id: string; label: string; pref: Pref<boolean> }) {
  return (
    <div class="appearance-row">
      <label class="appearance-name" for={id}>
        {label}
      </label>
      <input
        id={id}
        type="checkbox"
        role="switch"
        data-pap-key={`settings.appearance.${id.slice("appearance-".length).replaceAll("-", "_")}`}
        disabled={pref.value === undefined}
        checked={pref.value === true}
        onChange={(e) => void pref.set((e.target as HTMLInputElement).checked)}
      />
      <Err pref={pref} />
    </div>
  );
}

export function Appearance() {
  const scheme = usePref<string>("scheme_mode");
  const accent = usePref<string>("accent_color");
  const textScale = usePref<number>("text_scale");
  const mode = usePref<string>("wallpaper_mode");
  const bundled = usePref<string>("bundled_wallpaper");
  const photo = usePref<string>("wallpaper_photo");
  const minutes = usePref<number>("slideshow_minutes");
  const icons = usePref<boolean>("desktop_icons");
  const dockHides = usePref<boolean>("dock_autohide");
  const lockClock = usePref<string>("lock_clock_style");

  const [photos, setPhotos] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const fail = useCallback((e: unknown) => {
    setStatus(null);
    setError(words(e));
  }, []);

  const loadPhotos = useCallback(
    () =>
      appCall({ call: "wallpaper_list" }).then((r) => {
        setPhotos(Array.isArray(r) ? (r as string[]) : []);
      }, fail),
    [fail],
  );

  useEffect(() => {
    void loadPhotos();
  }, [loadPhotos]);

  const current = mode.value;
  const showsPhotos = current === "photo" || current === "slideshow";

  const addPhoto = () => {
    setError(null);
    setStatus(null);
    setBusy(true);
    appCall({ call: "wallpaper_pick_photo" })
      .then(async (r) => {
        // Cancelled: nothing changes.
        if (typeof r !== "string") return;
        await loadPhotos();
        if (current === "photo") await photo.set(r);
        else if (current !== "slideshow") {
          await photo.set(r);
          await mode.set("photo");
        }
      }, fail)
      .finally(() => setBusy(false));
  };

  const removePhoto = (name: string) => {
    setError(null);
    appCall({ call: "wallpaper_remove_photo", args: { name } }).then(async () => {
      await loadPhotos();
      // The host put the wallpaper back to a bundled picture if this was the
      // one showing; its own change makes no event, so the page says so too
      // (writing what is already stored changes nothing).
      if (current === "photo" && name === photo.value) await mode.set("bundled");
    }, fail);
  };

  const exportTheme = () => {
    setError(null);
    setStatus(null);
    appCall({ call: "theme_export" }).then((r) => {
      if (typeof r === "string") setStatus(`Saved ${r}.`);
    }, fail);
  };

  const importTheme = () => {
    setError(null);
    setStatus(null);
    appCall({ call: "theme_import" }).then((r) => {
      if (typeof r === "string") setStatus(`Now using the theme "${r}".`);
    }, fail);
  };

  const step = textScale.value === undefined ? undefined : nearestStep(textScale.value);
  const chosenPhoto = photo.value !== undefined && photos.includes(photo.value) ? photo.value : undefined;

  return (
    <main class="appearance" aria-label="Appearance">
      {error ? (
        <p class="appearance-error" role="alert">
          {error}
        </p>
      ) : null}

      <section aria-labelledby="appearance-scheme-h">
        <h2 id="appearance-scheme-h">Light or dark</h2>
        <Radios
          label="Light or dark"
          className="appearance-choices"
          options={SCHEMES}
          value={scheme.value}
          onPick={(v) => void scheme.set(v)}
        />
        <Err pref={scheme} />
      </section>

      <section aria-labelledby="appearance-accent-h">
        <h2 id="appearance-accent-h">Accent colour</h2>
        <Radios
          label="Accent colour"
          className="appearance-swatches"
          options={ACCENTS}
          value={accent.value}
          onPick={(v) => void accent.set(v)}
        />
        <Err pref={accent} />
      </section>

      <section aria-labelledby="appearance-text-h">
        <h2 id="appearance-text-h">Text size</h2>
        <div class="appearance-row">
          <label class="appearance-name" for="appearance-text">
            Make text bigger or smaller
          </label>
          <input
            id="appearance-text"
            type="range"
            min={0}
            max={TEXT_STEPS.length - 1}
            step={1}
            disabled={step === undefined}
            value={step ?? 2}
            aria-valuetext={step === undefined ? undefined : `${Math.round(sizeAt(step) * 100)}%`}
            onChange={(e) => void textScale.set(sizeAt(Number((e.target as HTMLInputElement).value)))}
          />
          <span class="appearance-value">{step === undefined ? "" : `${Math.round(sizeAt(step) * 100)}%`}</span>
          <Err pref={textScale} />
        </div>
        <p class="appearance-sample" style={{ fontSize: `${(step === undefined ? 1 : sizeAt(step)) * 100}%` }}>
          The quick brown fox jumps over the lazy dog.
        </p>
      </section>

      <section aria-labelledby="appearance-wall-h">
        <h2 id="appearance-wall-h">Wallpaper</h2>
        <Radios
          label="Wallpaper"
          className="appearance-choices"
          options={MODES}
          value={current}
          onPick={(v) => void mode.set(v)}
        />
        <Err pref={mode} />

        {current === "bundled" ? (
          <Radios
            label="Picture"
            className="appearance-pictures"
            options={BUNDLED.map((b) => ({ ...b, image: bundledUrl(b.value) }))}
            value={bundled.value}
            onPick={(v) => void bundled.set(v)}
          />
        ) : null}

        {current === "time-of-day" ? (
          <p class="appearance-note">
            The wallpaper changes with the sun: dawn, day, dusk and night.
          </p>
        ) : null}

        {current === "slideshow" ? (
          <div class="appearance-row">
            <label class="appearance-name" for="appearance-minutes">
              Change the picture
            </label>
            <select
              id="appearance-minutes"
              disabled={minutes.value === undefined}
              value={minutes.value === undefined ? "" : String(minutes.value)}
              onChange={(e) => void minutes.set(Number((e.target as HTMLSelectElement).value))}
            >
              {minutes.value !== undefined && !MINUTES.includes(minutes.value) ? (
                <option value={String(minutes.value)}>{`Custom: ${minutes.value} minutes`}</option>
              ) : null}
              {MINUTES.map((m) => (
                <option key={m} value={String(m)}>
                  {minutesLabel(m)}
                </option>
              ))}
            </select>
            <Err pref={minutes} />
          </div>
        ) : null}

        {showsPhotos ? (
          <div class="appearance-photos">
            {current === "slideshow" ? (
              <p class="appearance-note">
                {photos.length === 0
                  ? "Add photos to start the slideshow. Until then the wallpaper stays a picture."
                  : "The slideshow shows all of these photos in turn."}
              </p>
            ) : null}
            {photos.length > 0 ? (
              <div
                class="appearance-photo-list"
                role={current === "photo" ? "radiogroup" : "list"}
                aria-label="Your photos"
              >
                {photos.map((name, i) => (
                  <div key={name} class="appearance-photo" role={current === "photo" ? undefined : "listitem"}>
                    {current === "photo" ? (
                      <button
                        type="button"
                        class="appearance-photo-pick"
                        role="radio"
                        aria-checked={name === chosenPhoto}
                        aria-label={`Photo ${i + 1}`}
                        onClick={() => void photo.set(name)}
                      >
                        <img class="appearance-thumb" src={photoUrl(name)} alt="" />
                      </button>
                    ) : (
                      <img class="appearance-thumb" src={photoUrl(name)} alt="" />
                    )}
                    <button
                      type="button"
                      class="appearance-small"
                      aria-label={`Remove photo ${i + 1}`}
                      onClick={() => removePhoto(name)}
                    >
                      Remove
                    </button>
                  </div>
                ))}
              </div>
            ) : null}
            <button type="button" class="appearance-small" disabled={busy} onClick={addPhoto}>
              {current === "slideshow" ? "Add photos…" : "Choose a photo…"}
            </button>
            <Err pref={photo} />
            <p class="appearance-note">
              Plutos keeps its own copy of each photo, so the original can move or go.
            </p>
          </div>
        ) : null}
      </section>

      <section aria-labelledby="appearance-desktop-h">
        <h2 id="appearance-desktop-h">Desktop</h2>
        <Switch id="appearance-icons" label="Show icons on the desktop" pref={icons} />
        <Switch id="appearance-dock-hide" label="Automatically hide and show the dock" pref={dockHides} />
      </section>

      {LOCK_OPTIONS ? (
        <section aria-labelledby="appearance-lock-h">
          <h2 id="appearance-lock-h">Lock screen</h2>
          <div class="appearance-row">
            <label class="appearance-name" for="appearance-lock-clock">
              Clock style
            </label>
            <select
              id="appearance-lock-clock"
              disabled={lockClock.value === undefined}
              value={lockClock.value ?? ""}
              onChange={(e) => void lockClock.set((e.target as HTMLSelectElement).value)}
            >
              {lockClock.value === undefined ? <option value="">Not available yet</option> : null}
              <option value="large">Large</option>
              <option value="small">Small</option>
            </select>
            <Err pref={lockClock} />
          </div>
        </section>
      ) : null}

      <section aria-labelledby="appearance-theme-h">
        <h2 id="appearance-theme-h">Themes</h2>
        <div class="appearance-row">
          <span class="appearance-name">Share how Plutos looks, or use a theme file</span>
          <button type="button" class="appearance-small" onClick={exportTheme}>
            Save theme…
          </button>
          <button type="button" class="appearance-small" onClick={importTheme}>
            Use a theme…
          </button>
        </div>
        <p class="appearance-note">A theme sets the colours, text size, pointer size, sounds and wallpaper picture. It can't run anything.</p>
        {status ? (
          <p class="appearance-note" role="status">
            {status}
          </p>
        ) : null}
      </section>
    </main>
  );
}
