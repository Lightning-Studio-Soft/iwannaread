# OCR on the GPU

OCR (PP-OCRv6 through ONNX Runtime) can now run on the GPU through ONNX Runtime's **WebGPU** execution provider. WebGPU is Dawn over Vulkan, so the same build covers NVIDIA, AMD and Intel. It is on by default (`advanced.ocr_gpu = true`, `iwannaread run --ocr-gpu on|off`). On the real-card PC, with the 12 GB NVIDIA card, OCR's median time halved (143 → 71 ms). Here, on the AMD Radeon 8060S, it fell from 258–355 ms to 148–151 ms. On every frame tested, the GPU read exactly the text the CPU read.

Evidence: [`docs/verification/phase2/ocr-gpu/`](../verification/phase2/ocr-gpu/).

## What changed

- `iwr_vision::engines::EngineOptions::gpu` asks for `[WebGPU, CPU]`. ONNX Runtime then gives the GPU every node it can run and keeps the rest on the CPU.
- `iwr_vision::engines::gpu_provider_available()` reports whether the loaded ONNX Runtime has the WebGPU provider at all. nixpkgs' build has none, so the dev shell and the Nix package always read on the CPU.
- `crates/app/src/gpu.rs`, `ocr_on_gpu`: the app asks for the GPU only when three things hold:
  - the setting is on;
  - the loaded ONNX Runtime has WebGPU;
  - Vulkan lists a real GPU (discrete, integrated or virtual; never a CPU rasterizer such as lavapipe).

  `run` decides once per process and logs `OCR device report={…}`. `iwannaread probe` prints the same under `ocr`, and the pipeline log's `ocr_ready` event carries `gpu`.
- The Flatpak ships `packaging/flatpak/onnxruntime-webgpu.yml`: `libonnxruntime.so.1.27.0` from Microsoft's `onnxruntime-webgpu` 1.27.0 wheel on PyPI (MIT), pinned by PyPI's SHA-256. Only the C library is installed. It needs only glibc and libstdc++: Dawn is linked in and opens the runtime's `libvulkan.so.1` when the provider starts. The source-built CPU module (`ort-source/onnxruntime.yml`) and Microsoft's CPU release (`onnxruntime-prebuilt.yml`) remain drop-ins for that one manifest line.

## Why the GPU check: a crash at exit

With no usable Vulkan, ONNX Runtime 1.27.0 still falls back to the CPU and reads correctly. But the process then dies at exit with SIGSEGV (status 139). The crash is a null call inside ONNX Runtime's `ReleaseEnv`, run from `ort`'s exit hook (`release_env_on_exit` in `.fini_array`). Two cases were tried, with the same result:

- no `libvulkan.so.1` at all;
- the loader present, but no driver (`VK_DRIVER_FILES=/nonexistent/icd.json`).

With a Vulkan GPU, the same program exits 0. The backtrace and the runs are in [`ocr-gpu-exit-crash.txt`](../verification/phase2/ocr-gpu/ocr-gpu-exit-crash.txt). On KDE, a crash at exit would raise a crash notification, so the app does not ask for WebGPU unless Vulkan lists a GPU.

Asking for WebGPU from an ONNX Runtime that lacks the provider (nixpkgs') is harmless: it exits 0 and reads on the CPU.

## Measurements

`crates/vision/examples/frame_bench.rs` times `TextReader::read` on whole frames, as a capture card's are read, and writes each frame's lines so that two runs can be compared line by line. The frames are a recorded menu (`.cache/replay/card-menu`, 1920×1080 frames of the MS2109 card); they stay in `.cache`.

On this workstation (AMD Radeon 8060S, RADV; shared machine, load average 17–43):

| Run | Frames × reads | Detect | Recognize | Total (median) |
|---|---|---|---|---|
| nixpkgs ONNX Runtime 1.27.1, CPU | 20 × 5 | 140 ms | 168 ms | 310 ms |
| WebGPU wheel 1.27.0, CPU | 20 × 5 | 179 ms | 248 ms | 437 ms |
| WebGPU wheel 1.27.0, **GPU** | 20 × 5 | 75 ms | 77 ms | **154 ms** |
| wheel, CPU, each frame read once | 40 × 1 (twice) | 123 / 145 ms | 134 / 177 ms | 258 / 355 ms |
| wheel, **GPU**, each frame read once | 40 × 1 (twice) | 73 / 73 ms | 77 / 75 ms | **151 / 148 ms** |

The GPU reads each frame once, as the app does, at p90 154–162 ms and at most 183 ms. On the CPU, the same reads swung with the machine's load, up to 685 ms. Reads take a few warm-up passes first: new input sizes compile shaders, and a 5-frame run with 1 warm-up read measured 259 ms ([`ocr-gpu-bench.jsonl`](../verification/phase2/ocr-gpu/ocr-gpu-bench.jsonl)).

**The same text:** the GPU read exactly what the CPU read, line for line, on 20/20, 40/40 and 40/40 frames (1,062 lines in each 40-frame run; [`ocr-gpu-same-text.jsonl`](../verification/phase2/ocr-gpu/ocr-gpu-same-text.jsonl)).

### The real-card PC

Both runs read the console through the card in the mirror, with OCR reading about 3 times a second ([`ocr-gpu-user-pc.jsonl`](../verification/phase2/ocr-gpu/ocr-gpu-user-pc.jsonl), [`probe`](../verification/phase2/ocr-gpu/ocr-gpu-user-pc-probe.json)):

| | Reads | p10 | p50 | p90 | max |
|---|---|---|---|---|---|
| CPU (Ryzen 5 9600X), 33 min | 6,562 | 129 ms | 143 ms | 148 ms | 187 ms |
| GPU (a 12 GB NVIDIA card), first minutes | 136 | 59 ms (detect) | 71 ms | 146 ms | 214 ms |

On the GPU, nearly every read is detection only (the text has not changed, so recognition is reused). Its time follows the card's clock. The 3080 Ti stays in power state P3 under this light, bursty load, and `nvidia-smi` showed its clock moving between 510 and 1575 MHz while the app read. In the log, detection drifts from 60 up to 90 ms, sits near 145 ms for a few reads, then drops back to 60. So the median halved, but the slowest tenth of the reads is no faster than the CPU.

The per-read file for the GPU run is missing. The real-card PC went off the network, and the failed fetch emptied the local copy. The numbers above were computed from the log while it was there.

The probe also showed that the user's NVIDIA driver now offers `PreMultiplied` alpha on Wayland Vulkan surfaces, so the overlay draws with Vulkan there, not the OpenGL fallback (`gpu.rs`).

### In the Flatpak, end to end

`scripts/e2e/packaging.sh flatpak-kde 240` runs the bundle on nested KWin with the KDE ScreenCast portal and the fake visual novel:

- **With the GPU:** 22/22 checks, including the new `ocr_on_the_gpu` and `app_quits_cleanly`. OCR used the Radeon 8060S (RADV) inside the sandbox, at p50 56 ms per read ([`results`](../verification/phase2/ocr-gpu/ocr-gpu-flatpak-gpu-results.json), [`meta`](../verification/phase2/ocr-gpu/ocr-gpu-flatpak-gpu-meta.json), [`OCR device`](../verification/phase2/ocr-gpu/ocr-gpu-flatpak-gpu-ocr-device.txt)).
- **With Vulkan hidden** (`IWR_PKG_NO_VULKAN=1`): 22/22, including `ocr_on_the_cpu_without_vulkan` and `app_quits_cleanly`. The app logged `"why":"Vulkan lists no device"`, read on the CPU (p50 128 ms), drew the overlay with OpenGL, and exited 0 ([`results`](../verification/phase2/ocr-gpu/ocr-gpu-flatpak-no-vulkan-results.json), [`meta`](../verification/phase2/ocr-gpu/ocr-gpu-flatpak-no-vulkan-meta.json)).
- [Screenshot](../verification/phase2/ocr-gpu/ocr-gpu-flatpak-04-line-02.png): the second line, 葵's 「また漫画を買うの？…」, translated in the bar above the game's box. Both runs' screenshots of this line were byte-identical (`cmp`), so one is kept.

`packaging.sh` now also records the app's exit status (`app_quits_cleanly`) and OCR's percentiles in `meta.json`. The Nix package kinds check `ocr_on_the_cpu`.

## Not adopted: detection on a smaller picture

Detection runs on the whole frame at full size: `limit_type: Min` only scales small crops up, and the long side is capped at 4000. `EngineOptions::det_max_side` scales a bigger picture down for detection only. The boxes are scaled back, and recognition still reads full-size crops (test: `scaled_down_detection_keeps_full_size_boxes`).

At 960, detection on the menu frames took about half the time. But the text changed on every 1920×1080 frame ([`ocr-gpu-det-max-side.jsonl`](../verification/phase2/ocr-gpu/ocr-gpu-det-max-side.jsonl)):

- some reads were better: one dialogue line kept its ellipsis (……), and a two-word English menu label its space;
- some were worse: "COLLECTION" became "OLLECTION", "STORY" split in two, and the song-select screen gained stray "0" and "福" lines.

The the console game screenshots are 947×533, so neither cap touched them. The timings for this comparison ([`…-timing.jsonl`](../verification/phase2/ocr-gpu/ocr-gpu-det-max-side-timing.jsonl)) were taken while another process held the GPU at 96%, so only their ratios mean anything. The app keeps the full size, and the option is kept for a scored evaluation (a truth file for 1080p card frames).

## Reproduce

```sh
# OCR speed on the GPU and on the CPU, with the Flatpak's ONNX Runtime (fetched and checked once)
nix develop -c crates/vision/scripts/webgpu-bench.sh .cache/replay/card-menu gpu.jsonl --gpu --passes 1 --warmup 3 --limit 40
nix develop -c crates/vision/scripts/webgpu-bench.sh .cache/replay/card-menu cpu.jsonl --passes 1 --warmup 3 --limit 40
#   add --det-max-side 960 for the smaller-picture comparison
# The Flatpak, end to end, with and without Vulkan
nix develop .#flatpak -c scripts/packaging/flatpak.sh build
nix develop .#flatpak -c scripts/packaging/flatpak.sh bundle
nix develop .#flatpak -c scripts/packaging/flatpak.sh install
nix develop -c scripts/e2e/packaging.sh flatpak-kde 240 OUT
IWR_PKG_NO_VULKAN=1 nix develop -c scripts/e2e/packaging.sh flatpak-kde 240 OUT2
```

The crash at exit: the same bench with `--gpu` and `VK_DRIVER_FILES=/nonexistent/icd.json` exits with status 139.

## Limits

- The Flatpak's ONNX Runtime is Microsoft's binary, not a source build. A WebGPU source build also needs Dawn's sources, which ONNX Runtime's CMake fetches during the build; Flathub would want them as pinned sources.
- Version 1.27.0 (the latest WebGPU wheel) against 1.27.1 for the CPU builds. The `ort` crate's `api-27` covers both.
- The real-card PC's slowest reads are still about 145 ms, while NVIDIA's power management keeps the clock low between reads.
- Dawn prints two warnings on stderr when the provider starts ("maxDynamicUniformBuffersPerPipelineLayout artificially reduced…"). They are harmless.
