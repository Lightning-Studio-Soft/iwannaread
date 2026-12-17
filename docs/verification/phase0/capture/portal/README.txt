Portal ScreenCast persistence in headless sway (capture-without-dialogs, part 2)
================================================================================

Date: 2026-10-08. Versions (nixpkgs): sway 1.12 (headless, GPU renderer),
xdg-desktop-portal 1.22.1, xdg-desktop-portal-wlr (xdpw) 0.8.4, PipeWire 1.6.9,
WirePlumber 0.5.18, ashpd 0.13.13 (client: spikes/capture/portal).

Reproduce (repo root, ~3 minutes, display number 128 = runtime dir /tmp/claude-1000/iwr-rt128):

    nix develop -c spikes/capture/portal/scripts/run.sh docs/verification/phase0/capture/portal

run.sh drives spikes/capture/portal/scripts/stack.sh, which starts, per phase:
scripts/nested/session.sh sway (headless), then a private session D-Bus
(scripts/session-bus.conf, socket $XDG_RUNTIME_DIR/portal-bus), PipeWire,
WirePlumber (hardware monitors disabled: config/90-iwr-no-hardware.conf),
xdg-permission-store, xdg-desktop-portal-wlr and the xdg-desktop-portal
frontend (XDG_CURRENT_DESKTOP=sway, XDG_DESKTOP_PORTAL_DIR holding wlr.portal
and config/sway-portals.conf). DBUS_SYSTEM_BUS_ADDRESS points at a nonexistent
socket and XDG_SESSION_ID is unset, so nothing can reach the real system bus,
logind or rtkit. "stack.sh stop" kills every process; $XDG_DATA_HOME (and with
it the permission store DB, $XDG_DATA_HOME/flatpak/db/screencast) is kept.

The client registers as host app io.github.iwannaread.Spike (a .desktop file is
written into the scratch $XDG_DATA_HOME/applications), asks for
persist_mode=2 (ExplicitlyRevoked), cursor hidden, one source, and passes the
token from the previous run if it has one.

Results (summary.txt has the exact lines)
-----------------------------------------
A  chooser_type=simple with a recording chooser (scripts/chooser.sh appends a
   line to chooser.log every time xdpw runs it), XDPW_PERSIST_MODE=permanent.
   A1  no token: chooser ran once (A1-chooser.log), stream node 42 (MONITOR
       HEADLESS-1, 1280x800), restore token returned (A1-start.json).
       Permission store now holds token -> {"io.github.iwannaread.Spike": yes,
       ("wlroots", 1, {output_name: HEADLESS-1})} (A1-permission-store.txt).
   --  every process stopped: sway, D-Bus, PipeWire, WirePlumber, permission
       store, xdpw, frontend. Only $XDG_DATA_HOME survives.
   A2  same token, fresh stack: Start succeeded WITHOUT running the chooser
       (no A2-chooser.log exists; chooser.sh creates it on its first run;
       summary: "chooser invocations since restart: 0"). xdpw logged
       "restore data available" / "restore_data.output_name: HEADLESS-1"
       (A2-xdpw.log). A frame was pulled from the stream (A2-frame.png,
       downscaled 1280x800 -> 640x400; shows the foot window "iwr-portal-game"
       with "PORTAL RESTORE TOKEN RUN A2" and a running clock).
   A3  token from A2, same stack: again no chooser run.
   Token behaviour: the frontend returns the SAME token string on every restore
   (A1 = A2 = A3). Source: xdg-desktop-portal 1.22.1
   src/xdp-session-persistence.c, replace_restore_token_with_data() deletes the
   stored entry on lookup and generate_and_save_restore_token() re-saves it
   under the existing token ("if (!*in_out_restore_token) generate"). Clients
   must still store whatever token each Start returns (the spec calls tokens
   single-use and other frontends may rotate them).

B  chooser_type=none (as the task asked), XDPW_PERSIST_MODE=permanent.
   B1 no token -> token; full restart; B2 with token -> Start succeeded, xdpw
   logged that it used the restore data (B2-xdpw.log). With chooser none there
   is never a dialog anyway: xdpw always picks output_name (or the first
   output) and only ever offers MONITOR sources in this mode
   (src/screencast/chooser.c, case XDPW_CHOOSER_NONE).

C  XDPW_PERSIST_MODE removed from xdpw's environment (C1-xdpw-environ.txt is
   empty; A-xdpw-environ.txt shows "permanent" for comparison).
   Expected per xdpw docs/code: no persistence. Observed: a restore token WAS
   returned (C1-start.json). C1-dbus-persist-messages.txt (dbus-monitor on the
   private bus) shows why: xdpw's Start reply carries persist_mode = 21845
   (0x5555, half of a heap pointer) plus restore_data. Bug in xdpw 0.8.4
   src/screencast/screencast.c, method_screencast_start(): the loop
   wl_list_for_each_reverse_safe(sess, ...) that finds the session has no
   "break", so after the loop "sess" points at the list head, and
   sess->screencast_data.persist_mode reads unrelated memory. Consequence: on
   xdpw 0.8.4 MONITOR sources persist whenever the client asks, whatever
   XDPW_PERSIST_MODE says (behaviour is undefined; do not rely on it either way).

D  WINDOW source: chooser prints "Window: <ext-foreign-toplevel identifier>" of
   a foot window (D-lswt.json). Start succeeded with source_type WINDOW and no
   size/position (D1-start.json); a frame of just that window was pulled
   (D1-frame.png, 1276x773, no sway title bar: window-only stream). But NO
   restore token: xdpw 0.8.4 only emits restore_data for outputs ("if
   (persist_mode != PERSIST_NONE && cast->target->output)"), so the frontend
   drops persistence (D1-permission-store.txt is empty). On wlroots compositors
   a window can be picked through xdpw, but never restored without a chooser.

Frame grabs: scripts/grab-frame.sh pulls 10 buffers with GStreamer
pipewiresrc (target-object = the node's object.serial, NOT its id) and keeps
the last non-empty one; the first buffer of an xdpw stream was all zeros
(A2-grab.log: f-000 mean=0). This connects to the private PipeWire directly
rather than through the portal's OpenPipeWireRemote fd; the fd was opened
successfully (A2-start.stderr) but not used.

Evidence files
--------------
summary.txt                      every result line printed by run.sh
A1/A2/A3/B1/B2/C1/D1-start.json  client output: streams, token used, token returned
*-start.stderr                   client stderr (app registration, PipeWire fd)
A1-chooser.log, C1-, D1-         chooser invocations (absent file = never invoked)
*-xdpw.log, *-frontend.log       daemon logs per run (xdpw at -l DEBUG, frontend --verbose)
A1/A2/D1-permission-store.txt    PermissionStore.List/Lookup("screencast", token)
A2-pw-node.json, D1-pw-node.json pw-dump of the stream node
A-pipewire-nodes.jsonl           all nodes after phase A: only Dummy/Freewheel drivers (no host devices)
A2-frame.png, D1-frame.png       one real frame from the MONITOR and WINDOW streams
C1-dbus-persist-messages.txt     D-Bus messages carrying persist_mode in phase C
C1-xdpw-environ.txt, A-xdpw-environ.txt  XDPW_* variables of the running xdpw
config/                          bus config, WirePlumber drop-in, xdpw config, portals.conf

Sandbox notes
-------------
- The first trial runs (18:12-18:14, not part of this evidence) ran with
  WirePlumber's default profile and no DBUS_SYSTEM_BUS_ADDRESS override:
  WirePlumber enumerated the host's ALSA cards, a USB webcam (v4l2) and BlueZ
  MIDI as suspended nodes, and PipeWire could reach rtkit on the system bus.
  The hardware monitors are now disabled and the system bus is blocked.
- dbus-daemon in session mode reads /etc/dbus-1/session.conf, which in this
  sandbox rejects every reply; use a self-contained config (config/session-bus.conf).
