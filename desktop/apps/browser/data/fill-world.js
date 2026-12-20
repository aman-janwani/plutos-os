// Plutos Browser's fill world (Task 45i, D1: saved passwords).
//
// The browser adds this to the page's top frame only, in the script world
// "plutos-fill", never in the page's own world: the page can't see or change
// anything here (its prototypes and globals are its own), and its handler,
// plutosFill, exists only in this world. It tells the browser two things:
//   - the person put focus in a password field: by pressing the pointer on
//     that very field, or with a Tab that moved focus there from the field
//     it was pressed in. A page's own focus() is never told, even right
//     after the person typed somewhere else;
//   - the person submitted a form with a password, by clicking one of its
//     submit buttons or pressing Enter in one of its fields: the user name and
//     the password. That is the one message with a value in it. A page's own
//     requestSubmit() or click() is never told.
// "The person" means events the browser itself delivered (isTrusted); a page
// can't make one. The script fills a field only when the browser calls
// __plutosFillNow, which the browser does only after the person's click in
// the fill window, and then only a visible, enabled field. It never logs.
(() => {
  "use strict";
  if (window.top !== window) return;
  const handlers = window.webkit && window.webkit.messageHandlers;
  const handler = handlers && handlers.plutosFill;
  if (!handler) return;

  const post = (message) => {
    try {
      handler.postMessage(JSON.stringify(message));
    } catch (_) {
      // Nothing to say: the page never hears from this world.
    }
  };

  const now = () => performance.now();
  const isPassword = (el) => el instanceof HTMLInputElement && el.type === "password";
  const isUserField = (el) =>
    el instanceof HTMLInputElement && ["text", "email", "tel"].includes(el.type);
  const isSubmitControl = (el) =>
    (el instanceof HTMLButtonElement && el.type === "submit") ||
    (el instanceof HTMLInputElement && (el.type === "submit" || el.type === "image"));
  // A field a person can see and type in: enabled, at least 4 by 4 pixels,
  // its middle inside the viewport, and neither it nor any element around it
  // hidden or faded out.
  const usable = (el) => {
    if (!el.isConnected || el.disabled || el.readOnly) return false;
    const r = el.getBoundingClientRect();
    if (r.width < 4 || r.height < 4) return false;
    const mx = r.x + r.width / 2;
    const my = r.y + r.height / 2;
    if (mx < 0 || my < 0 || mx > window.innerWidth || my > window.innerHeight) return false;
    for (let n = el; n instanceof Element; n = n.parentElement) {
      const style = getComputedStyle(n);
      if (style.display === "none" || style.visibility !== "visible") return false;
      if (parseFloat(style.opacity) <= 0.1) return false;
    }
    return true;
  };

  // The user name field that goes with a password field: a usable one marked
  // autocomplete="username" before it in its form, else the last usable text
  // field before it.
  const userFieldFor = (pw) => {
    const scope = pw.form ? Array.from(pw.form.elements) : Array.from(document.querySelectorAll("input"));
    const before = scope
      .slice(0, Math.max(0, scope.indexOf(pw)))
      .filter((el) => isUserField(el) && usable(el));
    return before.find((el) => /\busername\b/.test(el.autocomplete)) || before[before.length - 1] || null;
  };

  // What the person did last, as the browser delivered it.
  const PRESS_MS = 1000;
  const TAB_MS = 500;
  const SUBMIT_MS = 1000;
  let press = { el: null, at: -Infinity };
  // The person's last Tab: the element it left. Only the next focus counts,
  // and only if it moved away from that element.
  let tab = { from: null, at: -Infinity, ev: null };
  let intent = { form: null, at: -Infinity };

  // The password field the person last put focus in.
  let lastField = null;
  const tellFocus = (el) => {
    lastField = el;
    const r = el.getBoundingClientRect();
    post({
      kind: "focus",
      rect: { x: r.x, y: r.y, w: r.width, h: r.height },
      origin: location.origin,
      top: true,
      by_person: true,
    });
  };

  addEventListener(
    "pointerdown",
    (e) => {
      if (!e.isTrusted) return;
      press = { el: e.target, at: now() };
      // A press on a password field that already has focus counts as well.
      if (isPassword(e.target) && document.activeElement === e.target) tellFocus(e.target);
    },
    true,
  );
  addEventListener(
    "keydown",
    (e) => {
      if (!e.isTrusted) return;
      if (e.key === "Tab") tab = { from: e.target, at: now(), ev: e };
      if (e.key === "Enter" && e.target instanceof HTMLInputElement && e.target.form) {
        intent = { form: e.target.form, at: now() };
      }
    },
    true,
  );
  addEventListener(
    "click",
    (e) => {
      if (!e.isTrusted || !(e.target instanceof Element)) return;
      const control = e.target.closest("button, input");
      if (control && isSubmitControl(control) && control.form) intent = { form: control.form, at: now() };
    },
    true,
  );

  addEventListener(
    "focusin",
    (e) => {
      const el = e.target;
      // The first focus after a Tab is the Tab's own if it comes from the
      // Tab's default action: after the key's dispatch has finished (a
      // page's focus() inside its own key handler comes before), not
      // cancelled, and away from the element the Tab was pressed in.
      const ev = tab.ev;
      const tabbed =
        e.isTrusted &&
        ev !== null &&
        ev.eventPhase === Event.NONE &&
        !ev.defaultPrevented &&
        e.relatedTarget === tab.from &&
        now() - tab.at < TAB_MS;
      tab = { from: null, at: -Infinity, ev: null };
      if (!e.isTrusted || !isPassword(el)) return;
      const pressed = press.el === el && now() - press.at < PRESS_MS;
      if (pressed || tabbed) tellFocus(el);
    },
    true,
  );

  addEventListener(
    "submit",
    (e) => {
      const form = e.target;
      if (!(form instanceof HTMLFormElement) || !e.isTrusted) return;
      if (intent.form !== form || now() - intent.at > SUBMIT_MS) return;
      intent = { form: null, at: -Infinity };
      const pw = Array.from(form.elements).find((el) => isPassword(el) && el.value);
      if (!pw) return;
      const user = userFieldFor(pw);
      post({
        kind: "submit",
        trusted: true,
        top: true,
        origin: location.origin,
        user: user ? user.value : "",
        password: pw.value,
      });
    },
    true,
  );

  const put = (el, value) => {
    el.focus();
    el.value = value;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
  };

  // Called by the browser only, from this world, after the person's click.
  // Fills the password field the person last put focus in (else the first
  // usable one) and its user name field, if the document is still on
  // `origin`, and only fields a person can see and type in.
  globalThis.__plutosFillNow = (user, secret, origin) => {
    if (window.top !== window || location.origin !== origin) return false;
    let pw = lastField && isPassword(lastField) && usable(lastField) ? lastField : null;
    if (!pw) pw = Array.from(document.querySelectorAll("input")).find((el) => isPassword(el) && usable(el)) || null;
    if (!pw) return false;
    const userField = userFieldFor(pw);
    if (userField && user) put(userField, user);
    put(pw, secret);
    return true;
  };
})();
