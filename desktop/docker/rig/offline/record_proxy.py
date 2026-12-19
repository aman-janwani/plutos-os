#!/usr/bin/env python3
"""Passes the on-device model's calls through and writes each down (PAP Task 39).

    record_proxy.py LISTEN_PORT SERVER_PORT LOG

Listens on 127.0.0.1:LISTEN_PORT, where agentd looks for its on-device model,
and hands every request unchanged to the model's server on
127.0.0.1:SERVER_PORT. Both are this computer's loopback: nothing leaves it.
Each chat call is appended to LOG as one JSON line: the tool names offered,
the text the model was shown (the system prompt's length only), and what it
answered. The offline test reads them to see why a run went as it did.
"""

import http.client
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LISTEN, SERVER, LOG = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]


def note(body, status, answer):
    try:
        req = json.loads(body or b"{}")
        reply = json.loads(answer or b"{}")
    except ValueError:
        return
    msgs = req.get("messages") or []
    shown = [
        m.get("content") if isinstance(m.get("content"), str) else "(parts)"
        for m in msgs
        if m.get("role") != "system"
    ]
    system = next((m.get("content") or "" for m in msgs if m.get("role") == "system"), "")
    line = {
        "status": status,
        "tools": [t.get("function", {}).get("name") for t in req.get("tools") or []],
        "system_chars": len(system) if isinstance(system, str) else None,
        "shown": shown,
        "answer": ((reply.get("choices") or [{}])[0]).get("message"),
        "usage": reply.get("usage"),
    }
    with open(LOG, "a") as f:
        f.write(json.dumps(line) + "\n")


class Pass(BaseHTTPRequestHandler):
    def _pass(self, method):
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n) if n else None
        conn = http.client.HTTPConnection("127.0.0.1", SERVER, timeout=600)
        headers = {"Content-Type": self.headers.get("Content-Type", "application/json")}
        conn.request(method, self.path, body=body, headers=headers)
        resp = conn.getresponse()
        answer = resp.read()
        if method == "POST" and self.path.endswith("/chat/completions"):
            note(body, resp.status, answer)
        self.send_response(resp.status)
        self.send_header("Content-Type", resp.getheader("Content-Type", "application/json"))
        self.send_header("Content-Length", str(len(answer)))
        self.end_headers()
        self.wfile.write(answer)

    def do_POST(self):
        self._pass("POST")

    def do_GET(self):
        self._pass("GET")

    def log_message(self, *args):
        pass


ThreadingHTTPServer(("127.0.0.1", LISTEN), Pass).serve_forever()
