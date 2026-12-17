# Extra tools for the hooked-wine spike, pinned by the repo's flake.lock (no
# change to the flake itself). From the repo root:
#
#   nix build --no-link --print-out-paths -f spikes/hooked-wine/toolchain.nix <attr>
#
# It reads flake.lock and fetches the locked nixpkgs and rust-overlay by their
# narHash (already in the store after any `nix develop`), instead of
# `builtins.getFlake`, which copies the whole working tree (target/ and .cache/
# included) into the store on every call.
let
  lock = builtins.fromJSON (builtins.readFile ../../flake.lock);
  locked =
    name:
    let
      n = lock.nodes.${name}.locked;
    in
    builtins.fetchTarball {
      url = "https://github.com/${n.owner}/${n.repo}/archive/${n.rev}.tar.gz";
      sha256 = n.narHash;
    };
  pkgs = import (locked "nixpkgs") {
    system = "x86_64-linux";
    overlays = [ (import (locked "rust-overlay")) ];
  };
in
{
  # The flake's Rust has x86_64-pc-windows-gnu only; Textractor's x86 build
  # needs a 32-bit game, so add the i686 MinGW std.
  rust = pkgs.rust-bin.stable.latest.default.override {
    targets = [
      "x86_64-pc-windows-gnu"
      "i686-pc-windows-gnu"
    ];
  };
  mingw32-cc = pkgs.pkgsCross.mingw32.stdenv.cc;
  # dlltool, for windows-sys's raw-dylib imports.
  mingw32-binutils = pkgs.pkgsCross.mingw32.stdenv.cc.bintools;
  mingw32-pthreads = pkgs.pkgsCross.mingw32.windows.pthreads;
  # The i686 GCC uses the mcf thread model: libgcc_eh needs libmcfgthread.a.
  mingw32-mcfgthread = pkgs.pkgsCross.mingw32.windows.mcfgthreads;
  # Wine 11 in the new WoW64 mode: 64-bit Unix side, runs 32- and 64-bit PE.
  wine-wow64 = pkgs.wineWow64Packages.stable;
  # The `.#windows` shell's Wine (64-bit PE only).
  wine64 = pkgs.wine64;
}
