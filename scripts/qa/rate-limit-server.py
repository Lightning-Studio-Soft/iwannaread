"""A model mirror that rate-limits: the release QA's HTTP 429 run
(scripts/qa/rate-limit.sh). Serves `<repo>/resolve/<revision>/<path>` from
a models directory laid out as `<id>/<revision>/<path>` (the downloader's own
layout), after answering the first requests with HTTP 429.

    python3 -I rate-limit-server.py MODELS_DIR PORT_FILE LOG SCRIPT

SCRIPT is a comma-separated list, one entry per request from the first:
`429:<seconds>` (429 with Retry-After), `429` (without), `ok`. Requests past
the list get the last entry. Each request is logged as one JSON line.
"""

import glob
import http.server
import json
import os
import sys
import threading
import time

models, port_file, log_path, script = sys.argv[1:5]
steps = script.split(",")
lock = threading.Lock()
count = [0]


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        with lock:
            n = count[0]
            count[0] += 1
        step = steps[min(n, len(steps) - 1)]
        entry = {"n": n, "t": time.time(), "path": self.path, "step": step}
        if step.startswith("429"):
            self.send_response(429)
            if ":" in step:
                self.send_header("Retry-After", step.split(":", 1)[1])
                entry["retry_after"] = step.split(":", 1)[1]
            self.send_header("Content-Length", "0")
            self.end_headers()
            entry["status"] = 429
        else:
            rest = self.path.split("/resolve/", 1)[1]
            rev, path = rest.split("/", 1)
            found = glob.glob(os.path.join(glob.escape(models), "*", glob.escape(rev), path))
            if not found:
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                entry["status"] = 404
            else:
                size = os.path.getsize(found[0])
                self.send_response(200)
                self.send_header("Content-Length", str(size))
                self.end_headers()
                with open(found[0], "rb") as f:
                    while chunk := f.read(1 << 20):
                        self.wfile.write(chunk)
                entry["status"] = 200
                entry["bytes"] = size
        with lock, open(log_path, "a") as log:
            log.write(json.dumps(entry) + "\n")

    def log_message(self, *args):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
with open(port_file + ".tmp", "w") as f:
    f.write(str(server.server_address[1]))
os.rename(port_file + ".tmp", port_file)
server.serve_forever()
