# The iwannaread package (`nix build .#iwannaread`, `nix run .#iwannaread -- run …`).
#
# Built with the dev shell's Rust toolchain (flake.nix), so the package and the
# tests use the same compiler. Runtime pieces:
# - ONNX Runtime from nixpkgs (1.27.1), linked dynamically (`ort` with
#   ORT_LIB_LOCATION + ORT_PREFER_DYNAMIC_LINK, as in the dev shell); the
#   linker records its store path in the RUNPATH.
# - The libraries wgpu, winit and iced_layershell dlopen (Vulkan, GL, Wayland,
#   xkbcommon, X11) on LD_LIBRARY_PATH through the wrapper, the same list as the
#   dev shell's. GPU drivers come from the system (/run/opengl-driver on NixOS;
#   elsewhere use nixGL).
# - Noto Sans CJK through IWR_FONT_REGULAR / IWR_FONT_BOLD (only defaults: the
#   user's own setting wins).
# - llama-server (Vulkan, packaging/nix/llama-server.nix) for Settings > Local AI >
#   "Run by iwannaread", found at $out/libexec/iwannaread/llama-server.
# - Models are not part of the package: `iwannaread run` downloads them on
#   first use into $XDG_DATA_HOME/iwannaread/models (crates/app/src/first_run.rs).
{
  lib,
  makeRustPlatform,
  rust,
  src,
  makeWrapper,
  pkg-config,
  pipewire,
  onnxruntime,
  wayland,
  libxkbcommon,
  vulkan-loader,
  libGL,
  libx11,
  libxcursor,
  libxrandr,
  libxi,
  libxcb,
  fontconfig,
  freetype,
  noto-fonts-cjk-sans-static,
  llama-server,
}:
let
  rustPlatform = makeRustPlatform {
    cargo = rust;
    rustc = rust;
  };
  # dlopen()ed at run time (the dev shell's `runtimeLibs`).
  runtimeLibs = [
    wayland
    libxkbcommon
    vulkan-loader
    libGL
    libx11
    libxcursor
    libxrandr
    libxi
    libxcb
    fontconfig
    freetype
  ];
  fonts = "${noto-fonts-cjk-sans-static}/share/fonts/opentype/noto-cjk";
in
rustPlatform.buildRustPackage {
  pname = "iwannaread";
  version = "0.1.0";
  inherit src;

  cargoLock = {
    lockFile = src + "/Cargo.lock";
    # The playtron-os forks are git dependencies pinned by commit in
    # Cargo.lock; one crate per repository names its checkout's hash. After a
    # fork update, set the changed one to lib.fakeHash and copy the hash Nix
    # reports.
    outputHashes = {
      "cosmic-text-0.18.0" = "sha256-UXyfbx6insKWpzpT98z87LwIG5RafvbHfk4Ji+ialgU=";
      "cryoglyph-0.1.0" = "sha256-pFqA48pD1q8jEUaEHR6l7bPYHst/6nJNi4K2xbjLSdQ=";
      "iced_exdevtools-0.15.0-rc1" = "sha256-hNe8EmeEQbsMcBPYaEw1uq5IU6mo3MuDB5LcLjXqKzw="; # exwlshelleventloop
      "iced-0.15.0-dev" = "sha256-NJloYwV45z4AaPwO+hnkgrVuv/Gzk8uaBEkHdhkK+LA=";
      "naga-28.0.1" = "sha256-vfjEyCASZIXvenlcHBvmANL7HFaeV7s3f6zVpGZHO3A="; # wgpu
      "dpi-0.1.1" = "sha256-HOaAqEWzsPoXuhjUXmp72X+sZ8/YyDVCmTsb7Dn4kFU="; # winit
    };
  };

  cargoBuildFlags = [
    "-p"
    "iwannaread"
  ];
  # The tests need a compositor, models and fonts; they run in the dev shell
  # and CI (AGENTS.md), not in the sandboxed build.
  doCheck = false;

  nativeBuildInputs = [
    pkg-config
    makeWrapper
    rustPlatform.bindgenHook # libclang for the PipeWire bindings
  ];
  buildInputs = [
    pipewire
    onnxruntime
  ]
  ++ runtimeLibs;

  ORT_LIB_LOCATION = "${onnxruntime}/lib";
  ORT_PREFER_DYNAMIC_LINK = "1";
  # The binary must not keep the compiler alive (std's panic locations point
  # into rust-src when the toolchain ships it; see flake.nix).
  disallowedReferences = [ rust ];

  postInstall = ''
    # ort-sys copies the ONNX Runtime it linked next to the binary
    # (copy-dylibs) and the cargo install hook ships target/*.so. Drop the
    # copy: the RUNPATH then keeps nixpkgs' onnxruntime store path.
    rm -rf $out/lib
    install -Dm644 packaging/com.lightningstudiosoft.iwannaread.desktop \
      $out/share/applications/com.lightningstudiosoft.iwannaread.desktop
    install -Dm644 packaging/com.lightningstudiosoft.iwannaread.metainfo.xml \
      $out/share/metainfo/com.lightningstudiosoft.iwannaread.metainfo.xml
    install -Dm644 packaging/icons/com.lightningstudiosoft.iwannaread.svg \
      $out/share/icons/hicolor/scalable/apps/com.lightningstudiosoft.iwannaread.svg
    # Settings' "Fix" for a capture card stopped by USB power saving runs it
    # through pkexec (crates/app/src/cards.rs).
    install -Dm755 packaging/iwannaread-usb-power-fix $out/libexec/iwannaread-usb-power-fix
    # The local AI engine: the app looks in <prefix>/libexec/iwannaread/ (crates/local-ai/src/server.rs).
    install -d $out/libexec/iwannaread
    ln -s ${llama-server}/bin/llama-server $out/libexec/iwannaread/llama-server
    # The GPL and every third-party licence (scripts/notices.sh).
    install -Dm644 -t $out/share/licenses/iwannaread LICENSE THIRD-PARTY-NOTICES
    wrapProgram $out/bin/iwannaread \
      --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath runtimeLibs} \
      --set-default IWR_FONT_REGULAR ${fonts}/NotoSansCJK-Regular.ttc \
      --set-default IWR_FONT_BOLD ${fonts}/NotoSansCJK-Bold.ttc
  '';

  meta = {
    description = "Real-time screen translator for games, visual novels and manga";
    mainProgram = "iwannaread";
    platforms = [ "x86_64-linux" ];
  };
}
