# GNOME 51.0 (mutter, gnome-shell, gnome-desktop, gsettings-desktop-schemas)
# built from the upstream tarballs on top of the flake's nixpkgs, which only
# packages 50.4. Spike S1 only, not part of the flake:
#   nix build --impure -f spikes/x11-overlay/nix/gnome-51.nix gnome-shell -o .cache/gnome51/result-shell
# Everything else (glib, gjs, gtk4, wayland, libinput, pipewire, ...) in that
# nixpkgs already meets the 51 minimums. Each override below says why it exists.
let
  nixpkgs = builtins.getFlake "github:NixOS/nixpkgs/e7439b6b14ad3cc35d05608ebca9bce01a25f5f8";
  pkgs = nixpkgs.legacyPackages.x86_64-linux;
  # Mutter 51 needs gsettings-desktop-schemas >= 51.rc (nixpkgs has 50.1); every
  # other dependency in nixpkgs is already new enough. Used by mutter and
  # gnome-shell only, so nothing else is rebuilt.
  gds51 = pkgs.gsettings-desktop-schemas.overrideAttrs (old: {
    version = "51.0";
    src = pkgs.fetchurl {
      url = "https://download.gnome.org/sources/gsettings-desktop-schemas/51/gsettings-desktop-schemas-51.0.tar.xz";
      sha256 = "1e2419a5f21d26c324b28ae1c00e29e9175e8b596fff385a04c2172b36652226";
    };
  });
  # gnome-shell 51 imports GnomeQR-4.0 (libgnome-qr), new in gnome-desktop 51.
  gd51 = (pkgs.gnome-desktop.override { gsettings-desktop-schemas = gds51; }).overrideAttrs (old: {
    version = "51.0";
    src = pkgs.fetchurl {
      url = "https://download.gnome.org/sources/gnome-desktop/51/gnome-desktop-51.0.tar.xz";
      sha256 = "9ebeb9f1769d3c310caeadd921ab34c8f264b92937740518b3bc859a579a6912";
    };
  });
  mutter51 = (pkgs.mutter.override { gsettings-desktop-schemas = gds51; }).overrideAttrs (old: {
    version = "51.0";
    # Another input propagates gsettings-desktop-schemas 50.1; put 51 first.
    preConfigure = "export PKG_CONFIG_PATH=${gds51}/share/pkgconfig:$PKG_CONFIG_PATH\n" + (old.preConfigure or "");
    # Mutter 51 renumbered its API: libmutter-51, lib/mutter-51, share/mutter-51.
    passthru = old.passthru // { libmutter_api_version = "51"; };
    # The only nixpkgs patch is a backport already in 51.0.
    patches = [ ];
    # Legacy NVIDIA EGLStream support was removed in 51 (meson options gone).
    mesonFlags = builtins.filter
      (f: !(pkgs.lib.hasPrefix "-Degl_device" f || pkgs.lib.hasPrefix "-Dwayland_eglstream" f))
      old.mesonFlags;
    src = pkgs.fetchurl {
      url = "https://download.gnome.org/sources/mutter/51/mutter-51.0.tar.xz";
      sha256 = "5d28f3ae225692428fcafb96500d673f34328b698b86960c9c1460d0b1d983b3";
    };
  });
  shell51 = (pkgs.gnome-shell.override { mutter = mutter51; gsettings-desktop-schemas = gds51; gnome-desktop = gd51; }).overrideAttrs (old: {
    version = "51.0";
    preConfigure = "export PKG_CONFIG_PATH=${gds51}/share/pkgconfig:$PKG_CONFIG_PATH\n" + (old.preConfigure or "");
    # Mutter 51 reads keys that only exist in the 51 schemas: list them first.
    preFixup = "gappsWrapperArgs+=(--prefix XDG_DATA_DIRS : ${gds51}/share/gsettings-schemas/${gds51.name})\n" + (old.preFixup or "");
    # New build dependencies in 51.
    buildInputs = old.buildInputs ++ [ pkgs.libglycin pkgs.json-glib pkgs.librsvg pkgs.cairo pkgs.libgudev ];
    # 51 has no subprojects/extensions-app (nixpkgs edits it for 50).
    postPatch = ''
      patchShebangs src/data-to-c.py build-aux/generate-app-list.py
      rm -f man/gnome-shell.1 data/theme/gnome-shell-{light,dark}.css
      substituteInPlace meson.build \
        --replace-fail "gjs = find_program('gjs')" "gjs = find_program('${pkgs.lib.getExe pkgs.gjs}')"
    '';
    # Wrap only the D-Bus services that 51 still installs.
    postFixup = ''
      for svc in org.gnome.ScreenSaver org.gnome.Shell.Extensions org.gnome.Shell.Notifications org.gnome.Shell.Screencast; do
        if [ -e $out/share/gnome-shell/$svc ]; then wrapGApp $out/share/gnome-shell/$svc; fi
      done
      moveToOutput "share/doc" "$devdoc"
    '';
    # Two GDM-only nixpkgs patches do not apply to 51.0; the rest do.
    patches = builtins.filter
      (p: !(pkgs.lib.hasSuffix "greeter-logo-size.patch" (toString p)
            || pkgs.lib.hasSuffix "fingerprint-auth.patch" (toString p)))
      old.patches;
    src = pkgs.fetchurl {
      url = "https://download.gnome.org/sources/gnome-shell/51/gnome-shell-51.0.tar.xz";
      sha256 = "2179bab13af353427065096af8bf3d30da7b86e0c516e5ba86a14998af9575f6";
    };
  });
in { mutter = mutter51; gnome-shell = shell51; gsettings-desktop-schemas = gds51; gnome-desktop = gd51; }
