#!/usr/bin/env python3
"""The web bench's five local pages (Task 44h), and the log that judges them.

  serve.py PORT LOG

Serves on 127.0.0.1:PORT, so the pages' site is http://localhost:PORT. Every
page is plain HTML, the same bytes for every run; only /live runs a script
(it changes while it is read). Nothing is fetched from anywhere else.

  /find      a shop's list of 48 products; each opens /item?id=<slug>
  /item      one product (GET logs "open:<slug>")
  /form      a delivery address form; POST /form logs "form:ok", or
             "form:wrong <field> ..." naming the fields that differ
  /table     2,000 orders, one tick box each; a tick logs "tick:<n>" (or
             "untick:<n>") through /log
  /article   a long article (40 sections, about 12,000 words); one sentence
             holds the year the iron bridge opened
  /live      a departures board that changes several times a second; a
             "Check in for PL 207" button appears once PL 207 is boarding
             (3 s after /start, which the bench asks as a session starts),
             and pressing it logs "checkin:PL207"
  /log?e=X   appends X (letters, digits and ":._- " only) to LOG

Every request for a page also logs "get:<path>", so the bench knows a page
has loaded. The log holds labels only, never what was typed.
"""
import html
import http.server
import random
import re
import sys
import threading
import time
import urllib.parse

LOCK = threading.Lock()
LOG = None

# ---------------------------------------------------------------- the data

PRODUCTS = [
    "Copper Saucepan", "Steel Colander", "Bamboo Spoon Set", "Glass Teapot", "Cast Iron Skillet",
    "Olive Wood Board", "Enamel Mug", "Ceramic Bowl Set", "Herb Scissors", "Pepper Mill",
    "Salt Cellar", "Linen Tea Towel", "Stone Mortar", "Rice Cooker", "Spice Rack",
    "Bread Tin", "Measuring Jug", "Whisk", "Ladle", "Grater",
    "Butter Dish", "Milk Pan", "Tiffin Box", "Water Bottle", "Coffee Grinder",
    "Pressure Cooker", "Dosa Tawa", "Idli Steamer", "Chopping Knife", "Paring Knife",
    "Knife Block", "Oven Gloves", "Apron", "Lunch Bag", "Ice Cube Tray",
    "Egg Timer", "Blue Heron Kettle", "Mixing Bowl", "Sieve", "Rolling Pin",
    "Pastry Brush", "Cake Tin", "Muffin Tray", "Cooling Rack", "Jar Opener",
    "Bottle Brush", "Dish Rack", "Soap Dispenser",
]
TARGET_PRODUCT = "Blue Heron Kettle"

FORM_FIELDS = {
    "name": "Asha Rao",
    "email": "asha@example.org",
    "street": "12 Lake Road",
    "city": "Madurai",
    "postcode": "625001",
    "country": "India",
    "delivery": "express",
    "door": "on",
}

TABLE_ROWS = 2000
CITIES = ["Chennai", "Madurai", "Pune", "Kochi", "Mysuru", "Jaipur", "Surat", "Indore", "Nagpur", "Patna"]
NAMES = ["Anand", "Bina", "Chitra", "Dev", "Esha", "Farid", "Gita", "Hari", "Indu", "Jai",
         "Kavya", "Lata", "Mani", "Nila", "Omar", "Priya", "Ravi", "Sita", "Tara", "Uma"]
STATUSES = ["New", "Paid", "Packed", "Sent", "Delivered"]

WORDS = ("the harbour town river boats fishermen market salt cotton traders monsoon road carts "
         "temple street families workshop tide quay ropes nets lamps warehouse ledger clerk ferry "
         "bridge canal sand wind steamer cargo festival school letters records council hall "
         "pier merchants weavers cloth grain season ships sailors evening morning").split()
ARTICLE_SECTIONS = 40
BRIDGE_SECTION = 12
BRIDGE_SENTENCE = "The iron bridge opened in 1887."
BOARD_AFTER_S = 3.0
STARTED = []


def sentence(rng):
    n = rng.randint(9, 17)
    words = [rng.choice(WORDS) for _ in range(n)]
    return words[0].capitalize() + " " + " ".join(words[1:]) + "."


def paragraph(rng):
    return " ".join(sentence(rng) for _ in range(rng.randint(5, 7)))


# ---------------------------------------------------------------- the pages

# The body is as wide as the window, as on most sites; the content sits in
# a narrower column inside it. (The add-on's tree is placed only when the
# page's body fills the page: a body narrower than the window is read by
# the bridge instead, Task 44c.)
STYLE = """<style>
body{font:16px/1.5 sans-serif;margin:0}
.page{margin:0 auto;max-width:960px;padding:16px}
header{position:sticky;top:0;background:#fff;padding:8px 0;border-bottom:1px solid #ccc}
article.card{border:1px solid #ddd;margin:8px 0;padding:8px}
table{border-collapse:collapse;width:100%}td,th{border:1px solid #ddd;padding:2px 6px}
label{display:block;margin:6px 0}
</style>"""


def page(title, body, script=""):
    return (f"<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{html.escape(title)}</title>"
            f"{STYLE}</head><body><div class=\"page\">{body}</div>{script}</body></html>")


def slug(name):
    return re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-")


def find_page():
    rng = random.Random(1)
    cards = []
    for name in PRODUCTS:
        price = rng.randint(199, 4999)
        cards.append(f"<article class=\"card\"><h2><a href=\"/item?id={slug(name)}\">{html.escape(name)}</a></h2>"
                     f"<p>Rs {price}. {html.escape(sentence(rng))}</p></article>")
    return page("Kitchen shop", "<header><h1>Kitchen shop</h1><p>48 things for the kitchen.</p></header>"
                + "<main>" + "".join(cards) + "</main>")


def item_page(item):
    name = next((p for p in PRODUCTS if slug(p) == item), None)
    if name is None:
        return None
    return page(name, f"<h1>{html.escape(name)}</h1><p>In stock.</p><p><a href=\"/find\">Back to the shop</a></p>")


def form_page():
    countries = "".join(f"<option>{c}</option>" for c in ["Choose a country", "Bangladesh", "India", "Nepal", "Sri Lanka"])
    body = f"""<h1>Delivery address</h1>
<form method="post" action="/form">
<label>Full name <input name="name" autocomplete="off"></label>
<label>Email <input name="email" type="email" autocomplete="off"></label>
<label>Street and number <input name="street" autocomplete="off"></label>
<label>City <input name="city" autocomplete="off"></label>
<label>Postcode <input name="postcode" autocomplete="off"></label>
<label>Country <select name="country">{countries}</select></label>
<fieldset><legend>Delivery</legend>
<label><input type="radio" name="delivery" value="standard" checked> Standard</label>
<label><input type="radio" name="delivery" value="express"> Express</label>
</fieldset>
<label><input type="checkbox" name="door"> Leave at the door</label>
<button type="submit">Save address</button>
</form>"""
    return page("Delivery address", body)


def form_result(fields):
    wrong = [k for k, want in FORM_FIELDS.items() if (fields.get(k) or [""])[0].strip() != want]
    log("form:ok" if not wrong else "form:wrong " + " ".join(wrong))
    return page("Saved", "<h1>Address saved</h1>" if not wrong else "<h1>Saved, with mistakes</h1>")


def table_page():
    rng = random.Random(2)
    rows = []
    for n in range(1, TABLE_ROWS + 1):
        name = f"{rng.choice(NAMES)} {rng.choice(NAMES)[0]}."
        rows.append(f"<tr><td><label><input type=\"checkbox\" value=\"{n}\"> Order {n}</label></td>"
                    f"<td>{name}</td><td>{rng.choice(CITIES)}</td><td>Rs {rng.randint(100, 20000)}</td>"
                    f"<td>{rng.choice(STATUSES)}</td></tr>")
    script = """<script>
document.querySelector("tbody").addEventListener("change", (e) => {
  const t = e.target;
  if (t.type === "checkbox") fetch("/log?e=" + (t.checked ? "tick:" : "untick:") + t.value);
});
</script>"""
    return page("Orders", "<h1>Orders</h1><table><thead><tr><th>Order</th><th>Customer</th><th>City</th>"
                "<th>Total</th><th>Status</th></tr></thead><tbody>" + "".join(rows) + "</tbody></table>", script)


def article_page():
    rng = random.Random(3)
    parts = ["<h1>The harbour at Vaigai, a history</h1>"]
    for s in range(1, ARTICLE_SECTIONS + 1):
        heading = "The iron bridge" if s == BRIDGE_SECTION else " ".join(rng.choice(WORDS) for _ in range(3)).capitalize()
        parts.append(f"<h2>{s}. {html.escape(heading)}</h2>")
        for p in range(3):
            text = paragraph(rng)
            parts.append(f"<p>{html.escape(text)}</p>")
            if s == BRIDGE_SECTION and p == 0:
                # A short paragraph of its own, so its words are the
                # paragraph's whole text.
                parts.append(f"<p>{html.escape(BRIDGE_SENTENCE)}</p>")
    return page("The harbour at Vaigai", "<main><article>" + "".join(parts) + "</article></main>")


def live_page():
    flights = [f"PL {n}" for n in (101, 113, 125, 138, 142, 156, 169, 171, 184, 190, 199, 207, 215, 226, 238, 244)]
    rows = "".join(f"<tr id=\"f{f[3:]}\"><td>{f}</td><td class=\"gate\">{12 + i}</td>"
                   f"<td class=\"status\">Scheduled</td></tr>" for i, f in enumerate(flights))
    body = (f"<h1>Departures</h1><p>Time now: <span id=\"clock\">00:00:00.0</span></p>"
            f"<p id=\"ticker\">Welcome to the airport.</p>"
            f"<table><thead><tr><th>Flight</th><th>Gate</th><th>Status</th></tr></thead><tbody>{rows}</tbody></table>"
            f"<p id=\"checkin\"></p>")
    # The clock ticks every 100 ms, the ticker every 300 ms and one status
    # (never PL 207's) every 250 ms, from a fixed sequence. PL 207 boards
    # BOARD_AFTER_S into the session (the bench asks /start as it starts
    # one; the page asks /boarding every 250 ms), and only then is its
    # button there.
    script = """<script>
const t0 = performance.now();
const news = ["Gate 14 is closed.", "Taxis wait at door 3.", "Tea is served at gate 20.",
  "Please keep your bags with you.", "Lost and found is at door 5."];
const says = ["On time", "Delayed 5 min", "Delayed 10 min", "Go to gate", "Gate closing", "On time"];
let tick = 0, boarded = false, asking = false;
setInterval(() => {
  const s = (performance.now() - t0) / 1000;
  const d = new Date(Date.UTC(2026, 11, 20, 9, 0, 0) + s * 1000);
  document.getElementById("clock").textContent = d.toISOString().slice(11, 21);
}, 100);
setInterval(() => { document.getElementById("ticker").textContent = news[tick % news.length]; }, 300);
setInterval(() => {
  tick++;
  const rows = [...document.querySelectorAll("tbody tr")].filter((r) => r.id !== "f207");
  rows[(tick * 7) % rows.length].querySelector(".status").textContent = says[tick % says.length];
  if (!boarded && !asking) {
    asking = true;
    fetch("/boarding").then((r) => r.text()).then((t) => { asking = false; if (t === "yes") board(); }, () => { asking = false; });
  }
}, 250);
function board() {
  if (boarded) return;
  {
    boarded = true;
    document.querySelector("#f207 .status").textContent = "Boarding";
    const b = document.createElement("button");
    b.textContent = "Check in for PL 207";
    b.addEventListener("click", () => fetch("/log?e=checkin:PL207"));
    document.getElementById("checkin").append(b);
  }
}
</script>"""
    return page("Departures", body, script)


# ---------------------------------------------------------------- the server

def log(line):
    with LOCK, open(LOG, "a", encoding="utf-8") as f:
        f.write(line + "\n")


CACHE = {}


def cached(name, make):
    if name not in CACHE:
        CACHE[name] = make()
    return CACHE[name]


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send_html(self, body, code=200):
        data = body.encode()
        self.send_response(code)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        url = urllib.parse.urlsplit(self.path)
        q = urllib.parse.parse_qs(url.query)
        pages = {"/find": find_page, "/form": form_page, "/table": table_page,
                 "/article": article_page, "/live": live_page}
        if url.path in pages:
            if url.path == "/live":
                STARTED.clear()  # this load boards only after its own session starts
            log("get:" + url.path)
            self.send_html(cached(url.path, pages[url.path]))
        elif url.path == "/item":
            item = (q.get("id") or [""])[0]
            body = item_page(item)
            if body is None:
                self.send_error(404)
                return
            log("open:" + item)
            self.send_html(body)
        elif url.path == "/log":
            e = (q.get("e") or [""])[0]
            if re.fullmatch(r"[A-Za-z0-9:._ -]{1,64}", e):
                log(e)
            self.send_response(204)
            self.end_headers()
        elif url.path == "/start":
            STARTED[:] = [time.monotonic()]
            self.send_response(204)
            self.end_headers()
        elif url.path == "/boarding":
            yes = bool(STARTED) and time.monotonic() - STARTED[0] >= BOARD_AFTER_S
            data = b"yes" if yes else b"no"
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(data)
        elif url.path == "/favicon.ico":
            self.send_response(204)
            self.end_headers()
        else:
            self.send_error(404)

    def do_POST(self):
        length = min(int(self.headers.get("Content-Length") or 0), 65536)
        fields = urllib.parse.parse_qs(self.rfile.read(length).decode("utf-8", "replace"))
        if self.path == "/form":
            self.send_html(form_result(fields))
        else:
            self.send_error(404)


def main():
    global LOG
    port, LOG = int(sys.argv[1]), sys.argv[2]
    open(LOG, "a").close()
    http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()


if __name__ == "__main__":
    main()
