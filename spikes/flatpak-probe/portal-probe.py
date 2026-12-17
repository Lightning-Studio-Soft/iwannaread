#!/usr/bin/env python3
"""S4 stretch: ScreenCast portal capture from inside the Flatpak sandbox.

CreateSession -> SelectSources(MONITOR, persist_mode=2) -> Start ->
OpenPipeWireRemote, then one frame through GStreamer's pipewiresrc on the
fd the portal hands out. Prints a line-oriented report on stdout.

  portal-probe OUT.png [RESTORE_TOKEN]

Uses jeepney (pure Python, MIT) because the runtime's python3 has no gi.
"""

import glob
import os
import shutil
import subprocess
import sys

from jeepney import DBusAddress, MatchRule, message_bus, new_method_call
from jeepney.io.blocking import Proxy, open_dbus_connection
from jeepney.wrappers import unwrap_msg

DESKTOP = "/org/freedesktop/portal/desktop"
SCREENCAST = DBusAddress(DESKTOP, bus_name="org.freedesktop.portal.Desktop",
                         interface="org.freedesktop.portal.ScreenCast")
PROPS = DBusAddress(DESKTOP, bus_name="org.freedesktop.portal.Desktop",
                    interface="org.freedesktop.DBus.Properties")


def main() -> int:
    out = sys.argv[1] if len(sys.argv) > 1 else "/tmp/portal-frame.png"
    restore = sys.argv[2] if len(sys.argv) > 2 else ""
    print("mode:", "FLATPAK" if os.path.exists("/.flatpak-info") else "NATIVE")
    conn = open_dbus_connection(bus="SESSION", enable_fds=True)
    sender = conn.unique_name[1:].replace(".", "_")
    bus = Proxy(message_bus, conn)

    for prop in ("version", "AvailableSourceTypes", "AvailableCursorModes"):
        body = unwrap_msg(conn.send_and_get_reply(
            new_method_call(PROPS, "Get", "ss", (SCREENCAST.interface, prop))))
        print(f"portal.{prop}: {body[0][1]}")

    counter = [0]

    def request(method, signature, args):
        """Call a portal method and wait for its Request::Response."""
        counter[0] += 1
        token = f"iwr{counter[0]}"
        path = f"{DESKTOP}/request/{sender}/{token}"
        rule = MatchRule(type="signal", interface="org.freedesktop.portal.Request",
                         member="Response", path=path)
        bus.AddMatch(rule)
        options = args[-1]
        options["handle_token"] = ("s", token)
        with conn.filter(rule) as queue:
            unwrap_msg(conn.send_and_get_reply(new_method_call(SCREENCAST, method, signature, args)))
            signal = conn.recv_until_filtered(queue, timeout=30)
        code, results = signal.body
        results = {k: v[1] for k, v in results.items()}
        print(f"{method}: response={code} keys={sorted(results)}")
        if code != 0:
            raise SystemExit(f"{method} failed with response code {code}")
        return results

    session = request("CreateSession", "a{sv}", ({"session_handle_token": ("s", "iwrs")},))["session_handle"]
    print("session:", session)
    select = {"types": ("u", 1), "multiple": ("b", False), "persist_mode": ("u", 2)}
    if restore:
        select["restore_token"] = ("s", restore)
    request("SelectSources", "oa{sv}", (session, select))
    started = request("Start", "osa{sv}", (session, "", {}))
    streams = started.get("streams", [])
    print("streams:", [(node, {k: v[1] for k, v in props.items()}) for node, props in streams])
    print("restore_token:", started.get("restore_token", "<none>"))
    if not streams:
        raise SystemExit("no streams")
    node = streams[0][0]

    body = unwrap_msg(conn.send_and_get_reply(
        new_method_call(SCREENCAST, "OpenPipeWireRemote", "oa{sv}", (session, {}))))
    fd = body[0].to_raw_fd()
    print("pipewire_remote_fd:", fd)
    # The first buffer can be empty (all zero, alpha 0), so take five buffers as
    # opaque RGB and keep the last one. always-copy releases each PipeWire buffer
    # at once: xdpw has only two, and holding them starves it ("out of buffers").
    stem = out[:-4] if out.endswith(".png") else out
    for old in glob.glob(f"{stem}-buf*.png"):
        os.remove(old)
    cmd = ["gst-launch-1.0", "-q", "pipewiresrc", f"fd={fd}", f"path={node}", "always-copy=true", "num-buffers=5",
           "!", "videoconvert", "!", "video/x-raw,format=RGB", "!", "pngenc",
           "!", "multifilesink", f"location={stem}-buf%02d.png"]
    print("gst:", " ".join(cmd))
    try:
        proc = subprocess.run(cmd, pass_fds=[fd], timeout=30, capture_output=True, text=True)
        print("gst.exit:", proc.returncode, proc.stderr.strip()[-300:])
    except subprocess.TimeoutExpired:
        print("gst.exit: timeout")
    buffers = sorted(glob.glob(f"{stem}-buf*.png"))
    for b in buffers:
        print("buffer:", os.path.basename(b), os.path.getsize(b), "bytes")
    if buffers:
        shutil.copyfile(buffers[-1], out)
        print("frame:", out, os.path.getsize(out), "bytes (last buffer)")
        return 0
    print("frame: none")
    return 1


if __name__ == "__main__":
    sys.exit(main())
