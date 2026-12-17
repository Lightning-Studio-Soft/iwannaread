"""LunaTranslator's own network server code serving /api/ws/text/origin,
fed from a fixture, so the iwr-bus client is checked against Luna's
hand-written handshake and framing rather than a re-implementation.

    python3 -I -B luna_server.py <dir with Luna's tcpservice.py> <stubs dir> <port> <fixture.jsonl>

tcpservice.py is LunaTranslator's file, unmodified (downloaded at a pinned
commit by bus-hooked-interop.sh, never committed: Luna is GPL-3.0). The
TextOutputOrigin handler and the dispatch loop below mirror
network/server/servicecollection.py and textio/textoutput/websocket.py. The
only deviation: the listening socket is bound to 127.0.0.1, not 0.0.0.0.
"""
import importlib.util
import json
import socket
import sys
import time

src_dir, stubs_dir, port, fixture = sys.argv[1:5]
sys.path.insert(0, stubs_dir)
spec = importlib.util.spec_from_file_location("tcpservice", f"{src_dir}/tcpservice.py")
tcp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tcp)

wsoutputsave = []


class TextOutputOrigin(tcp.WSHandler):
    path = "/api/ws/text/origin"

    def parse(self, _):
        wsoutputsave.append(self)


class LoopbackService(tcp.TCPService):
    def init(self, port):
        self.server_socket = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.server_socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.server_socket.bind(("127.0.0.1", port))
        self.listen()


service = LoopbackService()
service.register(TextOutputOrigin)
service.init(int(port))
print(f"listening on 127.0.0.1:{port}", flush=True)

deadline = time.time() + 30
while not wsoutputsave and time.time() < deadline:
    time.sleep(0.05)
if not wsoutputsave:
    sys.exit("no client connected")
time.sleep(0.2)
with open(fixture, encoding="utf-8") as f:
    for line in f:
        if not line.strip():
            continue
        frame = json.loads(line)
        time.sleep(frame["after_ms"] / 1000)
        # textio/textoutput/websocket.py, Outputer.dispatch(text, isorigin=True)
        for handle in tuple(wsoutputsave):
            if isinstance(handle, TextOutputOrigin):
                handle.send_text(frame["text"])
        print(f"sent {frame['text']!r}", flush=True)
time.sleep(1)
service.stop()
