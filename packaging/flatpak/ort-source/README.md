# ONNX Runtime 1.27.1 from source (Flatpak module)

`onnxruntime.yml` is a flatpak-builder module that builds ONNX Runtime 1.27.1 from source, with no network access, in `org.freedesktop.Sdk//26.08`. It is the Flathub-style alternative to unpacking the upstream prebuilt `onnxruntime-linux-x64-1.27.1.tgz`.

It installs:

- `/app/lib/libonnxruntime.so.1.27.1` (soname `libonnxruntime.so.1`), with the `libonnxruntime.so.1` and `libonnxruntime.so` symlinks;
- `/app/lib/libonnxruntime_providers_shared.so` (14 KB; upstream ships it too);
- `/app/share/licenses/<app id>/onnxruntime/{LICENSE,ThirdPartyNotices.txt}`;
- headers in `/app/include/onnxruntime`, plus CMake and pkg-config files. The module's `cleanup` removes these from the final app.

It is a CPU-only build: no tests, Python, CUDA, ROCm or XNNPACK.

Use it from the app manifest:

```yaml
modules:
  - ort-source/onnxruntime.yml   # relative to the manifest's directory
  - name: iwannaread
    build-options:
      env:
        ORT_LIB_LOCATION: /app/lib
        ORT_PREFER_DYNAMIC_LINK: '1'
```

## How it builds offline

ONNX Runtime's CMake fetches its dependencies with FetchContent, using the URLs and SHA1s in `cmake/deps.txt`. Before downloading, it looks for a local mirror: `https://<host>/<path>` becomes `<source root>/mirror/<host>/<path>` (`onnxruntime_CMAKE_DEPS_MIRROR_DIR`, default `<source root>/mirror`).

Each dependency is a flatpak-builder `file` source placed at exactly that path, so CMake:

- reads every archive from disk;
- still checks it against deps.txt's SHA1 (flatpak-builder checks its sha256 first);
- still applies ONNX Runtime's own patches from `cmake/patches/`.

This needs **no patch** and no change to ONNX Runtime's CMake files. It needs no `FETCHCONTENT_SOURCE_DIR_*` either; those would skip upstream's patch steps.

`FETCHCONTENT_TRY_FIND_PACKAGE_MODE=NEVER` keeps CMake away from the SDK's own copies. The SDK ships abseil 20260817, which `find_package(absl 20250814)` would otherwise pick up. As a result, every dependency is the version deps.txt pins, linked in statically as in the upstream tarball.

`protoc` is built from the protobuf sources as a host tool during the same build. Python (needed by ONNX's `gen_proto.py`), `patch`, CMake 4.4 and Ninja all come from the SDK.

## Sources

The Linux CPU build uses 12 of the entries in deps.txt. The others (googletest, benchmark, XNNPACK, CUDA, DirectML, WebGPU, CoreML, pybind11, KleidiAI and so on) belong to options this build leaves off.

| deps.txt name | Version | Licence | sha256 |
|---|---|---|---|
| (ONNX Runtime itself) [v1.27.1.tar.gz](https://github.com/microsoft/onnxruntime/archive/refs/tags/v1.27.1.tar.gz) | 1.27.1 | MIT | `e53b06ccd454f56088fde374d1af6660ef111ca7ce7a98d62b274ff9094d3005` |
| abseil_cpp | 20250814.0 | Apache-2.0 | `b2bdcf6682d8cb53df365bcc5d6c318a22e55821d9978a10fdb61404c026daff` |
| re2 | 2024-07-02 | BSD-3-Clause | `a835fe55fbdcd8e80f38584ab22d0840662c67f2feb36bd679402da9641dc71e` |
| protobuf | v21.12 | BSD-3-Clause | `6a31b662deaeb0ac35e6287bda2f3369b19836e6c9f8828d4da444346f420298` |
| date | v3.0.1 | MIT | `f4300b96f7a304d4ef9bf6e0fa3ded72159f7f2d0f605bdde3e030a0dba7cf9f` |
| mp11 | boost-1.82.0 | BSL-1.0 | `81431bdc44c439a324e02c07ed067f8f556419fd86f2d8b486ff568df6aac899` |
| json (nlohmann) | v3.11.3 | MIT | `04022b05d806eb5ff73023c280b68697d12b93e1b7267a0b22a1a39ec7578069` |
| pytorch_cpuinfo | 403d652d | BSD-2-Clause | `357d9824b8d3f4c05f0b2287e45b4e0d982422c27b67b968eb23a643dc52b5e2` |
| microsoft_gsl | v4.2.1 | MIT | `c9291d95f5f6e5c561990d06a589b01d89e553d0f366f0ce723dd1788e7a6076` |
| safeint | 3.0.28 | MIT | `3ffbd9a2fdff45da77da3e7269e9aa512ea43bed5c38ce8fd8f3d1068a032c3f` |
| flatbuffers | v23.5.26 | Apache-2.0 | `57bd580c0772fd1a726c34ab8bf05325293bc5f9c165060a898afa1feeeb95e1` |
| onnx | v1.21.0 | Apache-2.0 | `b8b56570d94ecce49fee94e6380db456bb42035722b967015c9dd6459359433e` |
| eigen | 1d8b82b0 | MPL-2.0 | `6a60d76351f97132669daeeb721d6bf14b008101883ad2d687a3201c5c461eb0` |

- The URLs are exactly those in deps.txt, and every downloaded file also matches deps.txt's SHA1.
- mp11 is the only dependency for which ONNX Runtime gives no SHA1. CMake warns "File cannot be verified"; flatpak-builder's sha256 still covers it.
- ONNX Runtime builds Eigen with `EIGEN_MPL2_ONLY`.
- `ThirdPartyNotices.txt`, installed by `license-files`, carries the full licence texts.

## CMake options

`-DCMAKE_BUILD_TYPE=Release --compile-no-warning-as-error -DFETCHCONTENT_TRY_FIND_PACKAGE_MODE=NEVER -DFETCHCONTENT_QUIET=OFF -Donnxruntime_BUILD_SHARED_LIB=ON -Donnxruntime_BUILD_UNIT_TESTS=OFF -Donnxruntime_BUILD_BENCHMARKS=OFF -Donnxruntime_ENABLE_PYTHON=OFF -Donnxruntime_USE_XNNPACK=OFF -Donnxruntime_USE_MIMALLOC=OFF`

flatpak-builder adds `-G Ninja -DCMAKE_INSTALL_PREFIX=/app -DCMAKE_INSTALL_LIBDIR=lib`.

`--compile-no-warning-as-error` is needed. ONNX Runtime marks its own targets `COMPILE_WARNING_AS_ERROR`, and GCC 16 reports `-Wmaybe-uninitialized` in `onnxruntime/core/optimizer/matmul_nbits_fusion.cc`. That would fail the build.

## Differences from the upstream release build

Upstream's `c-api-linux-cpu.yml` runs `build.py --config Release --enable_lto --use_vcpkg --use_binskim_compliant_compile_flags --build_shared_lib` on AlmaLinux 8. This module differs as follows:

- **No LTO.** The library is 26.2 MB, against upstream's 23.7 MB.
- **Dependencies come from FetchContent with deps.txt, not vcpkg.** That is CMake's default path.
- **The compiler is GCC 16.2 with the SDK's default flags:** `-O2 -g -Wp,-D_FORTIFY_SOURCE=3 -Wp,-D_GLIBCXX_ASSERTIONS -fstack-protector-strong -fstack-clash-protection -fcf-protection -fno-omit-frame-pointer …`, and `-O3 -DNDEBUG` from Release.
  - Upstream's flag set is almost the same, but uses `_FORTIFY_SOURCE=2`, keeps no frame pointer and adds `-Wl,-Bsymbolic-functions`.
  - The `-g` debug info (353 MB) goes into the `.Debug` extension, as usual on Flathub.
- **It needs GLIBC 2.43**, the Platform's glibc, where upstream needs 2.27. It also has no NEEDED entries for `libdl`, `librt` or `libpthread`.
- **`GetBuildInfoString()` shows no git commit**, because the source is a tarball and not a git checkout.
- The exported symbols are identical: `OrtGetApiBase` and `OrtSessionOptionsAppendExecutionProvider_CPU`, both with symbol version `VERS_1.27.1`. `onnxruntime_c_api.h` is byte-identical to upstream's.

## Build and test

```sh
nix develop .#flatpak -c bash packaging/flatpak/ort-source/build-test.sh
```

`build-test.sh` runs flatpak-builder on `test.yml` with `--user --disable-rofiles-fuse --ccache --keep-build-dirs --jobs=16`. It isolates flatpak from the session first:

- no session bus and no system bus;
- a private `XDG_RUNTIME_DIR`;
- `TMPDIR` under `.cache`;
- `FLATPAK_USER_DIR=.cache/packaging/flatpak-build-user`.

State, the build dir and logs go to `.cache/ort-source/`. The script stops if less than 20 GB is free.

`test.yml` (app id `com.lightningstudiosoft.OrtSourceTest`) builds the module, then compiles `ort-source-test.c` against it and runs it inside the build sandbox. Any failed check fails the build. The test checks that:

- `GetVersionString()` is `1.27.1`;
- `GetApi(27)` returns a table;
- `CPUExecutionProvider` is available;
- an `OrtEnv` and an `OrtSession` can be created;
- one `Run` of ONNX Runtime's own test model `mul_1.onnx` (130 bytes, embedded in the program) gives `Y = 1 4 9 16 25 36`.

## Results (2026-10-09)

**Build:** passed on the first attempt.

| | |
|---|---|
| Wall time | 943 s (15 min 43 s), both modules, cold ccache, including downloading 330 MB of sources. ONNX Runtime's configure step plus its 1181 Ninja steps took about 14 min. |
| Machine | 32 threads, 16 jobs, shared with other work. Load average 30.5 at the start and 10.2 at the end; 1-min samples ranged from 17 to 63. |
| Disk | The state dir was 7.1 GB with `--keep-build-dirs`, 5.7 GB of it the kept build tree. Without that it is 1.4 GB: cache, ccache and downloads. |

**Library:**

- `libonnxruntime.so.1.27.1` is 26,187,024 bytes, stripped.
- SONAME is `libonnxruntime.so.1`, and RPATH is `$ORIGIN` (upstream has RUNPATH `$ORIGIN`).
- NEEDED: `libstdc++.so.6 libm.so.6 libgcc_s.so.1 libc.so.6 ld-linux-x86-64.so.2`. All five are in `org.freedesktop.Platform//26.08`.

**Smoke test** (inside the build sandbox, and again with the Platform runtime's own `ld.so` and libraries):

```
ok    GetVersionString() = "1.27.1" (want "1.27.1")
ok    GetApi(27) = 0x792140ad32e0 (want non-NULL)
ok    GetApi(ORT_API_VERSION = 27) = 0x792140ad32e0
info  build: ORT Build Info: git-branch=, git-commit-id=, fp8-kv-cache=1, build type=Release
info  provider[0]: CPUExecutionProvider
ok    CPUExecutionProvider available (1 provider(s))
ok    CreateEnv
ok    CreateSessionFromArray (mul_1.onnx, 130 bytes)
ok    inputs = 1, outputs = 1 (want 1, 1)
ok    output Y: float[3,2], 6 elements (want float[3,2], 6)
info  Y = 1 4 9 16 25 36
ok    Run: Y = X * W matches 1 4 9 16 25 36
PASS (0 failure(s))
```

**Against the upstream prebuilt:** `compare.sh` ran iwannaread's real models through both libraries. Both runs used the same `ort-compare` binary (`ort-compare.c`, compiled in the SDK), the Platform's loader, `taskset -c 0-3`, 4 intra-op threads and spinning off.

To reproduce, compile `ort-compare` in the build dir's SDK sandbox. The headers come from the ONNX Runtime source tree, because the module's cleanup has already removed `/app/include`:

```sh
flatpak build --filesystem=$PWD/.cache/ort-source .cache/ort-source/build-dir \
  cc -std=c11 -O2 -o $PWD/.cache/ort-source/tools/ort-compare $PWD/.cache/ort-source/tools/ort-compare.c \
  -I<onnxruntime-1.27.1>/include/onnxruntime/core/session -L/app/lib -lonnxruntime -lm
```

Then unpack the upstream tgz into `.cache/ort-source/upstream/` and run `bash packaging/flatpak/ort-source/compare.sh`.

- **Outputs:** every output is **bit-identical** between the two libraries.
- **Latency:** within machine noise. The load average was 34–39 during the runs.

| Model, input | Source build, median ms (rounds 1 / 2) | Upstream, median ms (rounds 1 / 2) |
|---|---|---|
| PP-OCRv6 small det, 1×3×640×640 | 26.9 / 29.2 | 34.4 / 27.0 |
| PP-OCRv6 medium det, 1×3×640×640 | 105.9 / 98.2 | 99.1 / 98.8 |
| PP-OCRv6 small rec, 1×3×48×320 | 3.44 / 3.43 | 3.39 / 3.38 |
| opus-mt-ja-en encoder int8, 1×32 tokens | 1.18 / 1.20 | 1.16 / 1.23 |
| opus-mt-ja-en encoder fp32, 1×32 tokens | 2.89 / 2.84 | 2.83 / 2.79 |

**Logs** (not committed):

- `.cache/ort-source/logs/build-*.{log,meta,load}`;
- `logs/verify-platform.txt`;
- `logs/compare-upstream.txt`;
- `compare/compare.txt`.

**Not tested:**

- aarch64, which needs the same 12 dependencies, since KleidiAI is off by default;
- LTO (`-Donnxruntime_ENABLE_LTO=ON`);
- a build through flathub's builder.

## Files

| File | Purpose |
|---|---|
| `onnxruntime.yml` | The module |
| `test.yml`, `ort-source-test.c` | Test manifest and C smoke test |
| `build-test.sh` | Isolated flatpak-builder run of `test.yml` |
| `ort-compare.c`, `compare.sh` | Output and latency comparison with the upstream prebuilt |
