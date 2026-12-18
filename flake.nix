{
  description = "iwannaread: real-time screen translator";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
      ...
    }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };

      # Stable Rust plus the std libraries needed to `cargo check` the
      # portable crates for Windows and macOS from Linux.
      rust = pkgs.rust-bin.stable.latest.default.override {
        extensions = [ "rust-src" "clippy" "rustfmt" ];
        targets = [
          "x86_64-pc-windows-msvc"
          "x86_64-pc-windows-gnu"
          "aarch64-apple-darwin"
          "x86_64-apple-darwin"
        ];
      };

      # Libraries that winit, wgpu, iced_layershell and friends dlopen at runtime.
      runtimeLibs = with pkgs; [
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

      # Headless compositors and probes used by the L2/L3 tests and spikes.
      testTools = with pkgs; [
        sway
        grim
        wtype
        foot
        weston
        xorg-server # Xvfb
        xprop
        xwininfo
        xdotool
        wayland-utils
        imagemagick
        oxipng # lossless PNG optimiser for committed evidence
        jq
        dbus
        xwayland
        xwayland-satellite
        bubblewrap
        util-linux # taskset
        vulkan-tools
        gnuplot
      ];
      # Only what the package build reads, so editing docs or evidence does
      # not rebuild it.
      packageSrc = pkgs.lib.fileset.toSource {
        root = ./.;
        fileset = pkgs.lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./models.toml
          # The binary embeds both (crates/app/src/about.rs).
          ./LICENSE
          ./THIRD-PARTY-NOTICES
          ./crates
          ./third_party
          # Only what the package installs: Flatpak edits do not rebuild it.
          ./packaging/com.lightningstudiosoft.iwannaread.desktop
          ./packaging/com.lightningstudiosoft.iwannaread.metainfo.xml
          ./packaging/icons
          ./packaging/iwannaread-usb-power-fix
          # Workspace members: Cargo reads their manifests.
          ./tools/stimulus
          ./tools/wl-input
          ./tools/capture-probe
          ./tools/pipeline-report
          ./tools/cosmic-activate
          ./tools/hdmi-sim
          ./tools/minigames
          ./tools/x11-probe
        ];
      };
    in
    {
      # The app (docs/phase2/packaging.md):
      #   nix build .#iwannaread
      #   nix run .#iwannaread -- run --translator opus-mt
      packages.${system} = rec {
        # llama-server (Vulkan) at the release in packaging/llama-cpp.toml.
        llama-server = pkgs.callPackage ./packaging/nix/llama-server.nix { };
        iwannaread = pkgs.callPackage ./packaging/nix/package.nix {
          inherit llama-server;
          # The same Rust release as the dev shell, without rust-src: with it,
          # rustc writes the toolchain's store path into std's panic
          # locations, and the package's closure grew by 2.1 GB.
          rust = pkgs.rust-bin.stable.latest.minimal;
          src = packageSrc;
        };
        default = iwannaread;
      };

      # NixOS: `imports = [ iwannaread.nixosModules.default ];
      # programs.iwannaread.enable = true;`
      nixosModules.default =
        { lib, ... }:
        {
          imports = [ ./packaging/nix/module.nix ];
          programs.iwannaread.package = lib.mkDefault self.packages.${system}.iwannaread;
        };

      # `nix flake check` evaluates the module in a minimal system.
      checks.${system}.nixos-module =
        let
          eval = nixpkgs.lib.nixosSystem {
            inherit system;
            modules = [
              self.nixosModules.default
              {
                programs.iwannaread.enable = true;
                programs.iwannaread.phoneView.openFirewall = true;
                boot.isContainer = true;
                system.stateVersion = "26.05";
              }
            ];
          };
          cfg = eval.config;
          ok =
            builtins.elem self.packages.${system}.iwannaread cfg.environment.systemPackages
            && builtins.elem 47615 cfg.networking.firewall.allowedTCPPorts;
        in
        assert ok;
        pkgs.runCommand "iwannaread-nixos-module-check" { } "echo ok > $out";

      devShells.${system} = {
        default = pkgs.mkShell {
          packages =
            [
              rust
              pkgs.pkg-config
              pkgs.clang
              pkgs.mold
              pkgs.cargo-deny
              # THIRD-PARTY-NOTICES (scripts/notices.sh).
              pkgs.cargo-about
              pkgs.wayland-protocols
              pkgs.pipewire
              pkgs.onnxruntime
              pkgs.libxext
            ]
            ++ runtimeLibs
            ++ testTools;

          # The overlay loads these explicitly so text renders identically in
          # every compositor, whatever fontconfig has installed (OFL-1.1).
          IWR_FONT_REGULAR = "${pkgs.noto-fonts-cjk-sans-static}/share/fonts/opentype/noto-cjk/NotoSansCJK-Regular.ttc";
          IWR_FONT_BOLD = "${pkgs.noto-fonts-cjk-sans-static}/share/fonts/opentype/noto-cjk/NotoSansCJK-Bold.ttc";
          # The X11 capture tests' window manager (scripts/x11/session.sh).
          # A path, not a shell package: as an input its libraries joined
          # NIX_LDFLAGS, and the linker's COLLECT_GCC_OPTIONS outgrew the
          # 128 KB one environment string may hold (E2BIG).
          IWR_OPENBOX = "${pkgs.openbox}/bin/openbox";
          # The X11 overlay tests' compositing manager, a path for the same
          # reason (scripts/e2e/x11-overlay.sh, x11-run.sh).
          IWR_PICOM = "${pkgs.picom}/bin/picom";
          # The X11 settings and monitor tests: the clipboard owner a paste
          # reads, and RandR monitors (scripts/e2e/x11-settings.sh,
          # x11-monitors.sh). Paths for the same reason.
          IWR_XCLIP = "${pkgs.xclip}/bin/xclip";
          IWR_XRANDR = "${pkgs.xrandr}/bin/xrandr";
          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (runtimeLibs ++ [ pkgs.onnxruntime ]);
          # ort links the system ONNX Runtime instead of downloading binaries.
          ORT_LIB_LOCATION = "${pkgs.onnxruntime}/lib";
          ORT_PREFER_DYNAMIC_LINK = "1";
        };

        # GNOME Shell and Mutter, for the GNOME/XWayland fallback spike (S1).
        # Kept separate because it is large.
        # Nightly Rust for the L0 tests: Miri on `unsafe`, cargo-fuzz targets
        # (fuzz/) and AddressSanitizer. The latest nightly that ships Miri.
        nightly = pkgs.mkShell {
          packages =
            [
              (pkgs.rust-bin.selectLatestNightlyWith (
                toolchain:
                toolchain.default.override {
                  extensions = [ "rust-src" "miri" "llvm-tools-preview" ];
                }
              ))
              pkgs.cargo-fuzz
              pkgs.pkg-config
              pkgs.clang
              pkgs.wayland-protocols
              pkgs.pipewire
              pkgs.onnxruntime
              pkgs.libxext
            ]
            ++ runtimeLibs;
          IWR_FONT_REGULAR = "${pkgs.noto-fonts-cjk-sans-static}/share/fonts/opentype/noto-cjk/NotoSansCJK-Regular.ttc";
          IWR_FONT_BOLD = "${pkgs.noto-fonts-cjk-sans-static}/share/fonts/opentype/noto-cjk/NotoSansCJK-Bold.ttc";
          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (runtimeLibs ++ [ pkgs.onnxruntime ]);
          ORT_LIB_LOCATION = "${pkgs.onnxruntime}/lib";
          ORT_PREFER_DYNAMIC_LINK = "1";
        };

        gnome = pkgs.mkShell {
          packages =
            [
              rust
              pkgs.pkg-config
              pkgs.gnome-shell
              pkgs.mutter
              pkgs.glib
              pkgs.gnome-settings-daemon
              pkgs.iproute2
              pkgs.procps
              pkgs.fuse3
            ]
            ++ runtimeLibs
            ++ testTools;
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
          IWR_GNOME_XSETTINGS = "${pkgs.gnome-settings-daemon}/libexec/gsd-xsettings";
          IWR_XCLIP = "${pkgs.xclip}/bin/xclip";
        };

        # Local LLM translation (S3): llama.cpp with Vulkan for the iGPU.
        llm = pkgs.mkShell {
          packages = [ pkgs.llama-cpp-vulkan pkgs.vulkan-tools pkgs.ollama-vulkan ];
        };

        # Windows unit tests without Windows: cross-link with MinGW, run under Wine.
        #   nix develop .#windows -c cargo test --target x86_64-pc-windows-gnu -p iwr-core
        windows =
          let
            mingw = pkgs.pkgsCross.mingwW64;
          in
          pkgs.mkShell {
            packages = [
              rust
              mingw.stdenv.cc
              pkgs.wine64
            ];
            CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "x86_64-w64-mingw32-gcc";
            CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS = "-L native=${mingw.windows.pthreads}/lib";
            CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER = "wine";
            WINEDEBUG = "-all";
            # Keep Wine's prefix out of the user's home: a per-user directory
            # under /tmp (IWR_WINEPREFIX picks another), made here because Wine
            # needs its parent to exist.
            shellHook = ''
              export WINEPREFIX="''${IWR_WINEPREFIX:-/tmp/iwr-wineprefix-$(id -u)}"
              mkdir -p "$WINEPREFIX"
            '';
            # Never let Wine open windows (setup dialogs) on the live desktop.
            DISPLAY = "";
            WAYLAND_DISPLAY = "";
            WINEDLLOVERRIDES = "mscoree,mshtml=";
          };

        # Building the app's Flatpak (scripts/packaging/flatpak.sh) and the
        # S4 probe. flatpak-builder runs appstreamcli on the host to compose
        # the metainfo; desktop-file-validate lints the .desktop file.
        flatpak = pkgs.mkShell {
          packages = [
            pkgs.flatpak-builder
            pkgs.appstream
            pkgs.desktop-file-utils
            # flatpak.sh flathub-build serves the screenshots locally.
            pkgs.python3
          ]
          ++ testTools;
        };
      };

      # A KDE Plasma 6 VM for the Phase 1 exit test on real Plasma
      # (scripts/vm/kde/). Build its runner with
      # nix build .#nixosConfigurations.kde-test-vm.config.system.build.vm
      nixosConfigurations.kde-test-vm = nixpkgs.lib.nixosSystem {
        inherit system;
        modules = [ ./scripts/vm/kde/configuration.nix ];
      };
    };
}
