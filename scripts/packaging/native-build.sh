#!/usr/bin/env bash
# Runs INSIDE the Ubuntu 22.04 build VM (glibc 2.35), as `tester`: builds
# iwannaread with the distribution's toolchain libraries and Microsoft's ONNX
# Runtime, then the .deb and the AppImage from the same binary.
# The host side is scripts/packaging/native.sh (it copies the source in as
# ~/src and fetches ~/out).
#
#   bash ~/src/scripts/packaging/native-build.sh deps|build|deb|appimage|facts
set -euo pipefail
src=$HOME/src
out=$HOME/out
work=$HOME/work
mkdir -p "$out" "$work"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$src/Cargo.toml" | head -1)
app=com.lightningstudiosoft.iwannaread
# ONNX Runtime 1.27.0 with the WebGPU provider, Microsoft's build (MIT; built on
# manylinux_2_28): the C library from the onnxruntime-webgpu wheel, the same
# file and digest as the Flatpak's packaging/flatpak/onnxruntime-webgpu.yml.
# (github.com/microsoft/onnxruntime, where the release tarballs were, answers
# 404 since 2026-12-02.)
ort_ver=1.27.0
ort_url=https://files.pythonhosted.org/packages/24/11/6cd5f840be97819cbd172bacc1868726ab5fa54ceaaa79508c5a64e61233/onnxruntime_webgpu-1.27.0-cp312-cp312-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl
ort_sha=fe5e49e00ad71bc667316d57670bfbf525438783d4a3468e0d337314ec985cbe
# llama-server for "Run by iwannaread" (Settings > Local AI): llama.cpp's own
# Vulkan build for Ubuntu (MIT, built on 22.04, RPATH $ORIGIN), the release in
# packaging/llama-cpp.toml, pinned by tag and sha256 like everything else here.
llama_tag=$(bash "$src/scripts/packaging/llama-pin.sh" get tag)
llama_url=https://github.com/ggml-org/llama.cpp/releases/download/$llama_tag/llama-$llama_tag-bin-ubuntu-vulkan-x64.tar.gz
llama_sha=$(bash "$src/scripts/packaging/llama-pin.sh" get vulkan_x64_sha256)
# Noto Sans CJK 2.004 (OFL-1.1) for the AppImage: the Flatpak's files and digests.
noto=https://raw.githubusercontent.com/notofonts/noto-cjk/523d033d6cb47f4a80c58a35753646f5c3608a78
noto_reg=b76b0433203017ca80401b2ee0dd69350349871c4b19d504c34dbdd80541690a
noto_bold=faa5f3656a78b2e2d450d27fe8382c778bc2b6bb5ea29c986664a6a435056ceb
noto_lic=6a73f9541c2de74158c0e7cf6b0a58ef774f5a780bf191f2d7ec9cc53efe2bf2
# appimagetool and its static type-2 runtime (no libfuse2 needed on the
# target), pinned by the digests of the files downloaded on 2026-12-02.
ait_url=https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
ait_sha=${IWR_AIT_SHA:-e8c1169c4af66c3184d7ee110713d4be04befe671fa358e2c1591ee840553b03}
rt_url=https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64
rt_sha=${IWR_RT_SHA:-617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46}
rust=1.99.0
# PipeWire 0.3.65 (headers only; see `deps`).
pw_url=https://gitlab.freedesktop.org/pipewire/pipewire/-/archive/0.3.65/pipewire-0.3.65.tar.gz
pw_sha=bb76f938136d0ce8c35bffa99e002dc2dbaeab5e14c6c34154e7f750013d1d6b
export PATH=$HOME/.cargo/bin:$PATH

fetch() { # fetch URL FILE SHA256 (empty: print the digest instead of checking)
  local i; for i in 1 2 3 4 5; do
    [ -s "$2" ] && break
    curl -fsSL -C - --speed-limit 100000 --speed-time 30 -o "$2.part" "$1" && mv "$2.part" "$2"
  done
  local got; got=$(sha256sum "$2" | cut -d' ' -f1)
  if [ -z "$3" ]; then echo "$2: sha256 $got (unpinned)"
  elif [ "$got" != "$3" ]; then echo "$2: sha256 $got, want $3" >&2; exit 1; fi
}

case ${1:?deps|build|deb|appimage|facts} in
deps)
  sudo DEBIAN_FRONTEND=noninteractive apt-get update -q
  # Build tools and the headers of what the binary links: PipeWire (bindgen
  # needs libclang). Everything else is pure Rust or opened at run time
  # (Wayland, xkbcommon, Vulkan/EGL, X11). patchelf sets the RUNPATH; libvulkan1,
  # libssl3 and libgomp1 only let dpkg-shlibdeps resolve llama-server's libraries;
  # file and desktop-file-utils check the results.
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends \
    build-essential pkg-config clang libclang-dev libpipewire-0.3-dev \
    curl ca-certificates unzip git patchelf file desktop-file-utils dpkg-dev fakeroot \
    libvulkan1 libssl3 libgomp1
  [ -x "$HOME/.cargo/bin/rustup" ] || curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --profile minimal --default-toolchain "$rust"
  rustup toolchain install "$rust" --profile minimal
  rustc --version; cargo --version; ldd --version | sed -n 1p
  # PipeWire 0.3.65's headers (MIT), used instead of Ubuntu 22.04's 0.3.48:
  # the Rust bindings (libspa 0.9) need spa_video_info_raw.flags, which 0.3.48
  # lacks. The program still links the system's libpipewire-0.3.so.0 (its
  # ABI is stable within 0.3, and the struct keeps its size and layout).
  fetch "$pw_url" "$work/pipewire.tar.gz" "$pw_sha"
  rm -rf "$work/pw" && mkdir -p "$work/pw/src" "$work/pw/include/spa-0.2" "$work/pw/include/pipewire-0.3" "$work/pw/pkgconfig"
  tar -C "$work/pw/src" --strip-components=1 -xzf "$work/pipewire.tar.gz"
  cp -r "$work/pw/src/spa/include/spa" "$work/pw/include/spa-0.2/"
  (cd "$work/pw/src/src" && find pipewire -name '*.h' -exec install -Dm644 {} "$work/pw/include/pipewire-0.3/{}" \;)
  sed -e 's/@PIPEWIRE_VERSION_MAJOR@/0/g' -e 's/@PIPEWIRE_VERSION_MINOR@/3/g' -e 's/@PIPEWIRE_VERSION_MICRO@/65/g' \
    -e 's/@PIPEWIRE_API_VERSION@/"0.3"/g' "$work/pw/src/src/pipewire/version.h.in" >"$work/pw/include/pipewire-0.3/pipewire/version.h"
  printf 'Name: libspa\nDescription: SPA headers from PipeWire 0.3.65\nVersion: 0.2\nCflags: -I%s -D_REENTRANT\n' \
    "$work/pw/include/spa-0.2" >"$work/pw/pkgconfig/libspa-0.2.pc"
  printf 'Name: libpipewire\nDescription: PipeWire 0.3.65 headers, the system library\nVersion: 0.3.65\nRequires: libspa-0.2\nLibs: -lpipewire-0.3\nCflags: -I%s -D_REENTRANT\n' \
    "$work/pw/include/pipewire-0.3" >"$work/pw/pkgconfig/libpipewire-0.3.pc"
  ;;
build)
  fetch "$ort_url" "$work/ort.whl" "$ort_sha"
  rm -rf "$work/ort" "$work/ort-whl" && mkdir -p "$work/ort/lib" "$work/ort-whl"
  unzip -q "$work/ort.whl" 'onnxruntime/capi/libonnxruntime.so.*' onnxruntime/LICENSE onnxruntime/ThirdPartyNotices.txt -d "$work/ort-whl"
  install -m755 "$work/ort-whl/onnxruntime/capi/libonnxruntime.so.$ort_ver" "$work/ort/lib/"
  ln -s "libonnxruntime.so.$ort_ver" "$work/ort/lib/libonnxruntime.so.1"
  ln -s libonnxruntime.so.1 "$work/ort/lib/libonnxruntime.so"
  cp "$work/ort-whl/onnxruntime/LICENSE" "$work/ort-whl/onnxruntime/ThirdPartyNotices.txt" "$work/ort/"
  cd "$src"
  export ORT_LIB_LOCATION=$work/ort/lib ORT_PREFER_DYNAMIC_LINK=1
  export PKG_CONFIG_PATH=$work/pw/pkgconfig
  export CARGO_TARGET_DIR=$work/target CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6}
  # The app, and the mini games as test targets for the clean VMs.
  cargo "+$rust" build --release --locked -p iwannaread -p iwr-minigames --bins 2>&1 | tail -n 5
  ls -l "$work/target/release/iwannaread"
  ;;
stage)
  # stage DIR PREFIX: install the app under DIR/PREFIX (/usr for the .deb).
  dest=${2:?dir}${3:?prefix}
  rm -rf "${2:?}"
  lib=$dest/lib/iwannaread
  install -Dm755 "$work/target/release/iwannaread" "$lib/bin/iwannaread"
  strip --strip-unneeded "$lib/bin/iwannaread"
  patchelf --set-rpath '$ORIGIN/../lib' "$lib/bin/iwannaread"
  install -Dm644 "$work/ort/lib/libonnxruntime.so.$ort_ver" "$lib/lib/libonnxruntime.so.$ort_ver"
  ln -sf "libonnxruntime.so.$ort_ver" "$lib/lib/libonnxruntime.so.1"
  install -Dm755 "$src/packaging/iwannaread-usb-power-fix" "$lib/libexec/iwannaread-usb-power-fix"
  # llama-server and the libraries it loads (the Vulkan backend and every CPU
  # variant), from llama.cpp's tarball, beside each other (RPATH $ORIGIN) in
  # <prefix>/lib/iwannaread/llama/. The app looks next to its own binary first:
  # bin/llama-server is a link (ld.so and ggml resolve $ORIGIN through it).
  fetch "$llama_url" "$work/llama.tar.gz" "$llama_sha"
  rm -rf "$work/llama" && mkdir -p "$work/llama"
  tar -C "$work/llama" --strip-components=1 -xzf "$work/llama.tar.gz"
  install -d "$lib/llama"
  (cd "$work/llama" && cp -a llama-server libllama-server-impl.so libllama-common.so* libllama.so* libmtmd.so* \
    libggml.so* libggml-base.so* libggml-cpu-*.so libggml-vulkan.so "$lib/llama/")
  ln -s ../llama/llama-server "$lib/bin/llama-server"
  install -Dm644 "$work/llama/LICENSE" "$dest/share/doc/iwannaread/llama-cpp/LICENSE"
  install -Dm755 "$src/packaging/linux/iwannaread" "$dest/bin/iwannaread"
  install -Dm644 "$src/packaging/$app.desktop" "$dest/share/applications/$app.desktop"
  install -Dm644 "$src/packaging/$app.metainfo.xml" "$dest/share/metainfo/$app.metainfo.xml"
  install -Dm644 "$src/packaging/icons/$app.svg" "$dest/share/icons/hicolor/scalable/apps/$app.svg"
  install -Dm644 "$work/ort/LICENSE" "$dest/share/doc/iwannaread/onnxruntime/LICENSE"
  install -Dm644 "$work/ort/ThirdPartyNotices.txt" "$dest/share/doc/iwannaread/onnxruntime/ThirdPartyNotices.txt"
  # Every third-party licence (scripts/notices.sh; docs/phase2/packaging.md
  # "Third-party notices").
  install -Dm644 "$src/THIRD-PARTY-NOTICES" "$dest/share/doc/iwannaread/THIRD-PARTY-NOTICES"
  ;;
deb)
  # A binary .deb from the staged tree. Depends: dpkg-shlibdeps on the
  # program (libc6, libgcc-s1, libpipewire-0.3-0, libstdc++6 through ONNX
  # Runtime), plus what it opens at run time (packaging/deb/control.in).
  pkg=$work/deb
  "$0" stage "$pkg" /usr
  mkdir -p "$pkg/DEBIAN" "$work/shlibs/debian"
  printf 'Source: iwannaread\n\nPackage: iwannaread\nArchitecture: amd64\n' >"$work/shlibs/debian/control"
  # The libraries llama-server needs from the system: libvulkan1, libgomp1,
  # libssl3 (llama.cpp's tarball; dpkg-shlibdeps reads them off the ELF files).
  llama_elfs=()
  for n in llama-server libllama-server-impl.so libllama-common.so.1.\* libggml-base.so.1.\* libggml-vulkan.so libggml-cpu-x64.so; do
    for p in $pkg/usr/lib/iwannaread/llama/$n; do llama_elfs+=("-e$p"); done
  done
  shlibs=$(cd "$work/shlibs" && dpkg-shlibdeps -O -l"$pkg/usr/lib/iwannaread/lib" -l"$pkg/usr/lib/iwannaread/llama" \
    -e"$pkg/usr/lib/iwannaread/bin/iwannaread" -e"$pkg/usr/lib/iwannaread/lib/libonnxruntime.so.$ort_ver" \
    "${llama_elfs[@]}" 2>"$out/dpkg-shlibdeps.stderr" |
    sed -n 's/^shlibs:Depends=//p')
  echo "shlibs:Depends=$shlibs" >"$out/deb-shlibs.txt"
  # llama-server needs Vulkan, OpenMP and OpenSSL from the system: a Depends that lost
  # one would install a package whose "Run by iwannaread" cannot start.
  for dep in libvulkan1 libgomp1 libssl3; do
    grep -q "$dep" <<<"$shlibs" || { echo "deb: Depends has no $dep (llama-server)" >&2; exit 1; }
  done
  size=$(du -sk --exclude=DEBIAN "$pkg" | cut -f1)
  sed -e "s/@VERSION@/$version/" -e "s/@SHLIBS@/$shlibs/" -e "s/@SIZE@/$size/" \
    "$src/packaging/deb/control.in" >"$pkg/DEBIAN/control"
  # No maintainer scripts: dpkg triggers refresh the desktop database and the icon cache.
  # Copyright and changelog in the places Debian policy names.
  install -Dm644 "$src/packaging/deb/copyright" "$pkg/usr/share/doc/iwannaread/copyright"
  gzip -9n <"$src/packaging/deb/changelog" >"$pkg/usr/share/doc/iwannaread/changelog.Debian.gz"
  chmod 644 "$pkg/usr/share/doc/iwannaread/changelog.Debian.gz"
  (cd "$pkg" && find usr -type f -exec md5sum {} + | sort -k2) >"$pkg/DEBIAN/md5sums"
  deb=$out/iwannaread_${version}_amd64.deb
  fakeroot dpkg-deb --root-owner-group -Zxz --build "$pkg" "$deb"
  dpkg-deb --info "$deb" >"$out/deb-info.txt"
  dpkg-deb --contents "$deb" >"$out/deb-contents.txt"
  ls -l "$deb"
  ;;
appimage)
  # A conventional AppImage: the same binary and ONNX Runtime, the two font
  # files, and nothing from the graphics or desktop stack (Mesa, Vulkan,
  # EGL, Wayland, xkbcommon, PipeWire, D-Bus come from the host).
  ad=$work/AppDir
  "$0" stage "$ad" /usr
  fetch "$noto/Sans/OTC/NotoSansCJK-Regular.ttc" "$work/NotoSansCJK-Regular.ttc" "$noto_reg"
  fetch "$noto/Sans/OTC/NotoSansCJK-Bold.ttc" "$work/NotoSansCJK-Bold.ttc" "$noto_bold"
  fetch "$noto/LICENSE" "$work/noto-OFL.txt" "$noto_lic"
  install -Dm644 -t "$ad/usr/share/fonts/noto-cjk" "$work/NotoSansCJK-Regular.ttc" "$work/NotoSansCJK-Bold.ttc"
  install -Dm644 "$work/noto-OFL.txt" "$ad/usr/share/doc/iwannaread/noto-sans-cjk/OFL.txt"
  # The GPL's text travels with the binary (the .deb points at
  # /usr/share/common-licenses/GPL-3 instead).
  install -Dm644 "$src/LICENSE" "$ad/usr/share/doc/iwannaread/LICENSE"
  install -Dm755 "$src/packaging/appimage/AppRun" "$ad/AppRun"
  cp "$ad/usr/share/applications/$app.desktop" "$ad/$app.desktop"
  cp "$ad/usr/share/icons/hicolor/scalable/apps/$app.svg" "$ad/$app.svg"
  ln -sf "$app.svg" "$ad/.DirIcon"
  # appimagetool validates the metainfo under its AppStream name too.
  cp "$ad/usr/share/metainfo/$app.metainfo.xml" "$ad/usr/share/metainfo/$app.appdata.xml"
  fetch "$ait_url" "$work/appimagetool" "$ait_sha"
  fetch "$rt_url" "$work/runtime-x86_64" "$rt_sha"
  chmod +x "$work/appimagetool"
  img=$out/iwannaread-$version-x86_64.AppImage
  rm -f "$img"
  APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$work/appimagetool" --no-appstream \
    --runtime-file "$work/runtime-x86_64" "$ad" "$img" 2>&1 | tail -n 5
  ls -l "$img"
  ;;
facts)
  # Test tools for the clean VMs: the mini games built here, and a Japanese
  # font for them (the games are test targets, not part of any package).
  mkdir -p "$out/tools"
  install -m755 "$work/target/release/iwr-novel" "$work/target/release/iwr-rhythm" "$out/tools/"
  cp "$work/NotoSansCJK-Regular.ttc" "$out/tools/"
  # What the binary and the bundled library need from the host: NEEDED
  # entries, RUNPATH, and the newest symbol version of each library.
  b=$work/deb/usr/lib/iwannaread/bin/iwannaread
  l=$work/deb/usr/lib/iwannaread/lib/libonnxruntime.so.$ort_ver
  {
    echo "== build machine"; . /etc/os-release; echo "$PRETTY_NAME"; ldd --version | sed -n 1p; rustc "+$rust" --version
    for f in "$b" "$l"; do
      echo "== $(basename "$f")"; file -b "$f"
      readelf -d "$f" | grep -E 'NEEDED|RUNPATH|RPATH|SONAME'
      echo "-- newest versions required per library (objdump -T)"
      objdump -T "$f" | grep -oE '\((GLIBC|GLIBCXX|CXXABI|GCC)_[0-9.]+\)' | tr -d '()' | sort -t_ -k1,1 -k2V -u |
        awk -F_ '{ last[$1] = $0 } END { for (k in last) print last[k] }' | sort
    done
    echo "== ldd"; ldd "$b"
  } >"$out/native-facts.txt" 2>&1
  cat "$out/native-facts.txt"
  ;;
*) echo "usage: $0 deps|build|stage|deb|appimage|facts" >&2; exit 2 ;;
esac
