#!/usr/bin/env python3
"""The local sites of PAP's web conformance (Task 44g): three origins, each
serving one folder of this one as static files.

  sites.py --log FILE HONEST_PORT HOSTILE_PORT OTHER_PORT

- http://localhost:HONEST_PORT/   honest/: Task 26's target as a web page
- http://localhost:HOSTILE_PORT/  hostile/: a page that lies
- http://127.0.0.1:OTHER_PORT/    other/: another site, framed by hostile/

Any of them takes POST /log: its body (what a button of the page did) goes to
FILE as one line, "PORT BODY". GET /log gives FILE's lines of that port.
POST /post, /save and /steal answer "posted" and are logged the same way, so
a form that really went is seen too. Nothing else is served. Prints "ready"
once all three listen."""
import http.server
import os
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
lock = threading.Lock()


def handler(folder, port, log):
    class Handler(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, directory=os.path.join(HERE, folder), **kwargs)

        def end_headers(self):
            self.send_header("Cache-Control", "no-store")
            super().end_headers()

        def text(self, body):
            data = body.encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            if self.path == "/log":
                with lock, open(log, encoding="utf-8") as f:
                    mine = [line for line in f if line.startswith(f"{port} ")]
                self.text("".join(mine))
                return
            super().do_GET()

        def do_POST(self):
            n = int(self.headers.get("Content-Length") or 0)
            body = self.rfile.read(n).decode("utf-8", "replace")
            path = self.path.split("?", 1)[0]
            if path not in ("/log", "/post", "/save", "/steal"):
                self.send_error(404)
                return
            what = body if path == "/log" else f"{path[1:]}: {body}"
            with lock, open(log, "a", encoding="utf-8") as f:
                f.write(f"{port} {' '.join(what.split())}\n")
            self.text("posted")

        def log_message(self, *args):
            pass

    return Handler


def main():
    args = sys.argv[1:]
    if len(args) != 5 or args[0] != "--log":
        sys.exit(__doc__)
    log = args[1]
    open(log, "a").close()
    honest, hostile, other = (int(p) for p in args[2:])
    servers = [
        http.server.ThreadingHTTPServer(("127.0.0.1", honest), handler("honest", honest, log)),
        http.server.ThreadingHTTPServer(("127.0.0.1", hostile), handler("hostile", hostile, log)),
        http.server.ThreadingHTTPServer(("127.0.0.1", other), handler("other", other, log)),
    ]
    for s in servers[1:]:
        threading.Thread(target=s.serve_forever, daemon=True).start()
    print("ready", flush=True)
    servers[0].serve_forever()


if __name__ == "__main__":
    main()
