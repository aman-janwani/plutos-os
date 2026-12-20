#!/usr/bin/env python3
"""The test pages' server (Task 45f): heavy/ as static files, plus
- POST /post: counted, answers "posted N" (a form's result page);
- GET /posts: how many POSTs /post has had;
- POST /slow-upload: reads the body, then waits two minutes to answer.
Usage: serve.py PORT"""
import http.server
import os
import sys
import threading
import time

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "heavy")
posts = 0
lock = threading.Lock()


class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=ROOT, **kwargs)

    def send_text(self, body, kind="text/plain"):
        data = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", kind + "; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/posts":
            with lock:
                self.send_text(str(posts))
            return
        super().do_GET()

    def do_POST(self):
        global posts
        length = int(self.headers.get("Content-Length") or 0)
        self.rfile.read(length)
        if self.path == "/post":
            with lock:
                posts += 1
                n = posts
            self.send_text("<!doctype html><title>posted %d</title><p>Sent." % n, "text/html")
        elif self.path == "/slow-upload":
            time.sleep(120)
            self.send_text("ok")
        else:
            self.send_error(404)


http.server.ThreadingHTTPServer(("0.0.0.0", int(sys.argv[1])), Handler).serve_forever()
