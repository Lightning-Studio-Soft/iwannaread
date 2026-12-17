# Sourced inside the sandbox (scripts/sandbox.sh). Needs HW_SCRATCH and HW_DISPLAY.
# Everything a Wine process or test client reads points at scratch space or at
# nothing: never the live session.
: "${HW_SCRATCH:?}" "${HW_DISPLAY:?}"
unset WAYLAND_DISPLAY XDG_SESSION_ID XDG_SEAT XDG_VTNR XDG_SESSION_TYPE \
  XDG_SESSION_CLASS XDG_SESSION_DESKTOP XDG_CURRENT_DESKTOP PULSE_SERVER \
  SWAYSOCK I3SOCK NIRI_SOCKET HYPRLAND_INSTANCE_SIGNATURE XDG_ACTIVATION_TOKEN \
  DESKTOP_STARTUP_ID
# The user's XDG_DOCUMENTS_DIR and friends: Wine links its shell folders to them.
for v in $(env | sed -n 's/^\(XDG_[A-Z]*_DIR\)=.*/\1/p'); do unset "$v"; done
export DISPLAY=:$HW_DISPLAY
export XDG_RUNTIME_DIR=/tmp/claude-1000/iwr-rt$HW_DISPLAY
export DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/iwr-hw-session-bus
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent/iwr-hw-system-bus
export HOME=$HW_SCRATCH/home
export XDG_CONFIG_HOME=$HOME/.config XDG_DATA_HOME=$HOME/.local/share \
  XDG_CACHE_HOME=$HOME/.cache XDG_STATE_HOME=$HOME/.local/state
export WINEPREFIX=$HW_SCRATCH/pfx WINEARCH=win64
export WINEDEBUG=${WINEDEBUG:--all}
# No menu entries or file associations (winemenubuilder writes to ~/.local),
# no Mono or Gecko install prompts.
export WINEDLLOVERRIDES="winemenubuilder.exe=d;mscoree,mshtml="
export LANG=C.UTF-8 LC_ALL=C.UTF-8
mkdir -p "$XDG_RUNTIME_DIR" "$HOME" && chmod 700 "$XDG_RUNTIME_DIR"
