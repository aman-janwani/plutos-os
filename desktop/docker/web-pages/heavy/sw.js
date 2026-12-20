// Test service worker (Task 45f): answers /sw-ping with its own count, which
// starts again at 1 if the worker is started again.
let n = 0;
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));
self.addEventListener("fetch", (e) => {
  if (new URL(e.request.url).pathname === "/sw-ping") {
    n++;
    e.respondWith(new Response(String(n)));
  }
});
