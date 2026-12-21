# What nixpkgs programs need from the host, for a machine that isn't NixOS.
# session.sh sources it; `iwr_host_env` exports the variables and prints them
# as shell lines for the session's env file. On NixOS it does nothing.
#
# - GL: nixpkgs' libglvnd and Mesa find drivers only through /run/opengl-driver,
#   which only NixOS makes. Without it no EGL display opens: cosmic-comp and
#   niri exit, and iced falls back to tiny-skia, whose opaque buffers paint the
#   game black. So point everything at the flake's own Mesa (llvmpipe, and
#   lavapipe for Vulkan; it also drives a real Mesa GPU if there is one).
# - Fonts: the fake game draws Japanese with the system's fonts. A bare Ubuntu
#   has none, so add the fonts the dev shell already has.
# shellcheck shell=bash

iwr_host_env() { # iwr_host_env <state-dir>; needs store_path (session.sh)
  local state=$1 mesa vars=()
  if [ ! -e /run/opengl-driver ] && [ -z "${__EGL_VENDOR_LIBRARY_FILENAMES:-}" ]; then
    mesa=$(store_path mesa) || return 1
    vars+=(
      "__EGL_VENDOR_LIBRARY_FILENAMES=$mesa/share/glvnd/egl_vendor.d/50_mesa.json"
      "LIBGL_DRIVERS_PATH=$mesa/lib/dri"
      "GBM_BACKENDS_PATH=$mesa/lib/gbm"
      "VK_DRIVER_FILES=$mesa/share/vulkan/icd.d/lvp_icd.x86_64.json"
      "LD_LIBRARY_PATH=$mesa/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    )
  fi
  if [ ! -e /etc/NIXOS ] && [ -z "${FONTCONFIG_FILE:-}" ] && [ -n "${IWR_FONT_REGULAR:-}" ]; then
    cat >"$state/fonts.conf" <<EOF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <include ignore_missing="yes">/etc/fonts/fonts.conf</include>
  <dir>$(store_path dejavu_fonts)/share/fonts</dir>
  <dir>$(dirname "$IWR_FONT_REGULAR")</dir>
  <cachedir>$state/cache/fontconfig</cachedir>
</fontconfig>
EOF
    vars+=("FONTCONFIG_FILE=$state/fonts.conf")
  fi
  [ ${#vars[@]} = 0 ] || export "${vars[@]}"
  [ ${#vars[@]} = 0 ] || printf 'export %q\n' "${vars[@]}" >"$state/host-env"
}
