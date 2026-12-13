// Serves dist/ for the tests, with the same Content-Security-Policy the page
// itself declares (so a violation shows up as a console error).
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize } from "node:path";

const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".woff2": "font/woff2", ".png": "image/png", ".webmanifest": "application/manifest+json" };
createServer(async (req, res) => {
  const path = new URL(req.url, "http://x").pathname;
  if (path === "/ready") return res.writeHead(200).end("ok");
  const file = normalize(join("dist", path === "/" ? "index.html" : path));
  if (file.startsWith("..")) return res.writeHead(403).end();
  try {
    const body = await readFile(file);
    res.writeHead(200, { "content-type": types[extname(file)] ?? "application/octet-stream", "cache-control": "no-store" }).end(body);
  } catch {
    res.writeHead(404).end("not found");
  }
}).listen(4173, "127.0.0.1");
