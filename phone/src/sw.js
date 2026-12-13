// The service worker: keeps the app's own files so it opens with no network,
// and shows content-free push notifications. It never sees the relay: the
// WebSocket is not a fetch, and nothing here caches anything but the app.
//
// The version and the file list below are filled in by build.mjs, so a new build gets a
// new cache and the old one is deleted.
const CACHE = "plutos-phone-__VERSION__";
const FILES = __FILES__;

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(CACHE).then((c) => c.addAll(FILES)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (event) => {
  const req = event.request;
  if (req.method !== "GET" || new URL(req.url).origin !== self.location.origin) return;
  event.respondWith(
    caches.match(req, { ignoreSearch: true }).then((hit) => hit || fetch(req)).catch(() => caches.match("./index.html")),
  );
});

// Content-free push: the payload is one letter and nothing else.
//   "q" Plutos has a question    "t" a task finished
// No push service, key or subscription exists yet (see src/push.ts).
const SENTENCES = {
  q: ["Plutos has a question", "Open the app to answer."],
  t: ["Task finished", "Open the app to see it."],
};
self.addEventListener("push", (event) => {
  let kind = "";
  try {
    kind = event.data ? event.data.text().trim().slice(0, 1) : "";
  } catch {
    kind = "";
  }
  const [title, body] = SENTENCES[kind] || ["Plutos", "Open the app."];
  event.waitUntil(self.registration.showNotification(title, { body, tag: "plutos-" + (kind || "x"), icon: "icons/icon-192.png" }));
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  event.waitUntil(
    self.clients.matchAll({ type: "window" }).then((all) => (all.length ? all[0].focus() : self.clients.openWindow("./"))),
  );
});
