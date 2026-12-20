"use strict";

const HOST = "org.pikkoos.browser_host";
const MAX_CHARS = 200000; // the host cuts at 200 KB too
const MAX_TITLE = 300;
const NO_HOST = "Page summary isn't available in this copy of Firefox.";

const shield = document.getElementById("shield");
const button = document.getElementById("summarise");
const result = document.getElementById("result");
const reply = document.getElementById("reply");
const tag = document.getElementById("tag");

let busy = false;

function show(text, where) {
  // Text nodes only: the reply is outside data and never becomes markup.
  reply.replaceChildren(document.createTextNode(String(text)));
  if (where === "device") tag.textContent = "on this device";
  else if (where === "cloud") tag.textContent = "in the cloud";
  tag.hidden = !where;
  if (!where) tag.textContent = "";
  result.hidden = false;
}

async function activeTab() {
  const tabs = await browser.tabs.query({ active: true, currentWindow: true });
  return tabs[0];
}

async function showShield() {
  try {
    const tab = await activeTab();
    const r = tab ? await browser.runtime.sendMessage({ type: "blocked", tabId: tab.id }) : null;
    const n = r && Number.isInteger(r.count) ? r.count : 0;
    shield.textContent = "Tracker shield: " + n + " blocked on this page";
  } catch (_) {
    shield.textContent = "Tracker shield: 0 blocked on this page";
  }
}

async function summarise() {
  if (busy) return; // one request per press
  busy = true;
  button.setAttribute("aria-busy", "true");
  try {
    const tab = await activeTab();
    // The page's visible text, read by a script put into the page only now,
    // because the person pressed the button: the add-on keeps no script in
    // any page.
    let page;
    try {
      const [run] = await browser.scripting.executeScript({
        target: { tabId: tab.id, frameIds: [0] },
        func: () => ({ title: document.title || "", text: document.body ? document.body.innerText || "" : "" }),
      });
      page = run && run.result;
    } catch (_) {
      show("This page can't be summarised.");
      return;
    }
    const text = Array.from(String((page && page.text) || "")).slice(0, MAX_CHARS).join("");
    const title = Array.from(String((page && page.title) || "")).slice(0, MAX_TITLE).join("");
    if (!text.trim()) {
      show("There is no text on this page to summarise.");
      return;
    }
    let r;
    try {
      r = await browser.runtime.sendNativeMessage(HOST, { type: "summarise", title, text });
    } catch (_) {
      show(NO_HOST);
      return;
    }
    if (r && r.type === "summary" && typeof r.text === "string") {
      show(r.text, r.where === "device" ? "device" : r.where === "cloud" ? "cloud" : null);
    } else if (r && r.type === "error" && typeof r.message === "string") {
      show(r.message);
    } else {
      show(NO_HOST);
    }
  } finally {
    busy = false;
    button.removeAttribute("aria-busy");
  }
}

// Reading pages (ADR-0043: off unless turned on in Plutos): offered only
// when Plutos wanted to read a page and the person hasn't allowed what that
// sends. Firefox asks them itself.
const PAGE_DATA = { data_collection: ["websiteActivity", "browsingActivity"] };
const pages = document.getElementById("pages");
const allow = document.getElementById("allow");

async function offerPages() {
  try {
    const r = await browser.runtime.sendMessage({ type: "pap-consent" });
    pages.hidden = !(r && r.wanted === true);
  } catch (_) {
    pages.hidden = true;
  }
}

allow.addEventListener("click", async () => {
  try {
    if (await browser.permissions.request(PAGE_DATA)) pages.hidden = true;
  } catch (_) {
    // Firefox said no, or can't ask: the offer stays.
  }
});

button.addEventListener("click", summarise);
showShield();
offerPages();
