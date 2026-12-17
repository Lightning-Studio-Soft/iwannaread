# Capture cards: `V4l2Source`

A console (a Nintendo Switch playing the console game) reaches the PC through an HDMI capture card on USB. `iwr_capture::v4l2::V4l2Source` reads that card as a `CaptureSource`, like a game window. This report covers the design, the formats, what it costs per frame, how it decides that the picture changed, the latency through v4l2loopback, and what is not verified yet.

Evidence: [`docs/verification/phase2/capture-card/`](../verification/phase2/capture-card/). Every file there starts with `capture-card-`.

## What was built

| Piece | Where | What it does |
|---|---|---|
| `SourceKind::External` | `crates/capture/src/lib.rs` | A picture from outside this PC. It never contains the overlay, so `excludes_overlays()` is true. It is not on this screen, so `Frame::geometry` is `None`. |
| `CaptureTarget::Device { device }` | `crates/capture/src/lib.rs` | `device` can be any of these:<br>• a path: `/dev/video2`, or a stable link such as `/dev/v4l/by-id/usb-…-video-index0`<br>• a node name: `video2`<br>• the device's name: an exact match first, otherwise a unique case-insensitive substring among the likely capture nodes |
| `list_capture_devices()` | `crates/capture/src/lib.rs` | Platform-neutral `CaptureDeviceInfo` (id, name, description, likely_capture). On Linux it reads sysfs only, and returns an empty list elsewhere. |
| `V4l2Source`, `V4l2Options`, `V4l2Stats` | `crates/capture/src/linux/v4l2/mod.rs` | The backend. |
| V4L2 ABI | `crates/capture/src/linux/v4l2/sys.rs` | Structures and ioctl numbers written by hand: no bindgen and no C at build time. Tests check them against the kernel headers ([`capture-card-abi.c`](../verification/phase2/capture-card/capture-card-abi.c) → [`capture-card-abi.txt`](../verification/phase2/capture-card/capture-card-abi.txt)). |
| Device access | `crates/capture/src/linux/v4l2/device.rs` | Opens one node, reads its capabilities, enumerates formats, sizes and frame intervals, and sets format and frame rate. Streams from memory-mapped buffers with `poll`. `write()` is there for the simulator. |
| Discovery | `crates/capture/src/linux/v4l2/sysfs.rs` | `list_devices()` and `resolve_device()`. Nothing is opened. |
| Format choice | `crates/capture/src/linux/v4l2/negotiate.rs` | `choose_format()`, a pure function tested against the format lists of real card families. |
| YCbCr → BGRA, MJPEG | `crates/capture/src/yuv.rs` | Pure functions, platform-neutral. |
| Change detection | `crates/capture/src/change.rs` | `Signature`, built from the mean brightness of each cell. Pure and platform-neutral. |
| `iwr-hdmi-sim` | `tools/hdmi-sim` | A fake HDMI capture card. It writes 1920×1080 at 60 fps into a v4l2loopback node, in YUYV, NV12 or MJPEG. |
| `iwr-capture-probe v4l2 list\|info\|capture` | `tools/capture-probe` | Reads the device through `V4l2Source` and measures it. |
| VM scripts | `scripts/vm/kde/capture-card.sh`, `-compare.sh`, `-collect.sh` | The measurement runs in the guest, and the host-side comparison and evidence collection. |

### Using it (for the pipeline)

```rust
use iwr_capture::{CaptureSource, CaptureTarget, SourceKind, V4l2Source};
use iwr_capture::v4l2::V4l2Options;

let mut src = V4l2Source::with_options(V4l2Options::default()); // or V4l2Source::new()
src.start(CaptureTarget::Device { device: "/dev/video2".into() }, max_fps)?;
assert_eq!(src.source_kind(), Some(SourceKind::External));
assert!(src.excludes_overlays());
let frame = src.next_frame(timeout)?; // Bgra8, whole-frame damage, damage_exact false, geometry None
```

- `V4l2Source` exists on Linux only, so the caller's match arm needs `#[cfg(target_os = "linux")]`. `list_capture_devices()` exists everywhere.
- `start` fails with one of these errors:

  | Error | When |
  |---|---|
  | `TargetNotFound` | No such device, or no name matches. |
  | `PermissionDenied` | `EACCES`: the user is not in `video` and has no seat ACL. |
  | `Unsupported` | The node is not a video capture node. A v4l2loopback node with `exclusive_caps=1` and no writer is one case; the message says so. |
  | `Backend` | Anything else. |

- `next_frame` returns `Stopped` when the device goes away (`ENODEV`).
- `stats()` returns the negotiated format, its colorimetry, and per-frame timings and counters. The probe prints them.
- Pass `max_fps` as you would for any other backend. OCR doesn't need more than 10–15 fps; at 10 fps, five of every six frames from a 60 fps card are skipped without being looked at (see Latency).

## Design

**Discovery never opens a device.** Opening a camera can switch it on, LED included. `list_devices()` reads only sysfs and `/dev/v4l/by-id`:
- `/sys/class/video4linux/videoN/{name,index,dev}`;
- the `device/` link: driver (`uvcvideo`), bus, and the USB device's `idVendor:idProduct`, product and link speed;
- the `by-id` links.

UVC devices register two nodes. Index 0 is video capture; index 1 is metadata, so `likely_capture()` is `index == 0`. On the host that is exactly the layout of the webcam ([`capture-card-host-safety.txt`](../verification/phase2/capture-card/capture-card-host-safety.txt), serials redacted).

v4l2loopback nodes have no `device/` link and carry the module's own attributes (`max_openers`, `buffers`), which is how they are recognised; checked in the VM ([`capture-card-vm-list.json`](../verification/phase2/capture-card/capture-card-vm-list.json)). Only `start` opens a node, and only the one the caller chose.

**Format.** `choose_format()` picks in this order:
1. **Size:** 1920×1080 if offered. Otherwise the largest size not above it; otherwise the smallest size above it.
2. **Frame rate:** per format, the fastest rate up to 60 fps (59.94 counts as 60).
3. **Format:** raw NV12, YUYV or UYVY when its best rate reaches 25 fps. Raw means no decode and no compression artefacts for OCR; at equal rates NV12 wins, because it moves the fewest bytes. Otherwise MJPEG at its best rate, and as a last resort raw at whatever rate it has.

The tests cover the two card families:
- An MS2109-class USB 2 stick: YUYV 1080p only at 5 fps, MJPEG 1080p at 30. It gets MJPEG.
- An MS2130-class USB 3 stick: YUYV and NV12 at 1080p60. It gets NV12 1080p60.

`V4l2Options::prefs` can force a format, size or rate cap.

**Colour.** Video formats are converted with BT.709. BT.601 is used only when the driver says so, or below 720 lines. The range is limited, unless the driver reports full range or the colorspace is JPEG. HDMI video is limited range almost always.
- `V4l2Options::color` overrides both. The conversion is fixed-point.
- Unit tests use the published SMPTE RP 219 BT.709 75% colour bars, plus 100% bars, in YUYV, UYVY and NV12, for both matrices and both ranges. Every pixel comes back within ±2.
- MJPEG is full-range BT.601 by definition, and `zune-jpeg` converts it.
- Many UVC devices send MJPEG without Huffman tables (the AVI1 convention). When there are none, an `AVI1` APP0 marker is inserted, and `zune-jpeg` then fills in the standard Annex K tables. The unit test and the `nodht` runs check this.

**Streaming.** A thread named `iwr-v4l2` dequeues buffers as fast as the device fills them. It copies each one into a one-frame slot, newest wins, and hands the buffer straight back, so the driver never runs out. Buffers are memory-mapped; four are requested.

**Changed or not.** Capture cards report no damage. MJPEG re-encodes every frame, so no two frames are equal, and pixel comparison is useless: between frames of a still picture, single pixels moved by up to 79 levels (138 with a poor encoder).
- Each frame gets a `Signature`: the mean brightness of every 16×16 cell, sampled every second pixel, so 64 samples a cell.
  - For YUYV, UYVY and NV12 it comes straight from the Y bytes, before any colour conversion, so an unchanged frame costs 0.3–0.5 ms and is never converted.
  - MJPEG has to be decoded first.
  - Identical MJPEG bytes count as unchanged without a decode.
- A frame is returned only when some cell moved by more than `ChangeConfig::threshold` from the last frame returned. It then carries whole-frame damage and `damage_exact: false`.
- Idle frames follow `Pacing::idle_interval` (1 s by default).

**Rate cap.** The card paces its frames, so the cap uses the frames' own timestamps rather than a timer. A frame is skipped without being examined when it comes less than 1/max_fps, minus half a device frame interval, after the last one examined. The next frame that is due is examined the moment it arrives.

A first version used the shared `Pacer`'s request timer. That made frames wait up to one frame interval in the slot: in those first runs, tick-to-frame took 10–17 ms at the median. With the timestamp cap it takes 4–7 ms (see Latency).

**Time.** Frames carry the V4L2 buffer timestamp, normalised with `clock::normalise` like every other backend. v4l2loopback stamps `CLOCK_MONOTONIC` at `write()`, with the end-of-frame source flag (`monotonic/eof`). UVC documents `CLOCK_MONOTONIC` at the start of the frame (not measured here). All 7,433 frames examined in the final runs were on the monotonic clock: none realtime, none arrival.

## How it was measured

The KDE VM (`scripts/vm/kde/`) loads v4l2loopback: `devices=1 video_nr=20 card_label="iwr HDMI sim" exclusive_caps=1 max_buffers=4`. Guest kernel 6.18.55, 8 vCPUs under KVM on the Strix Halo host. Each run:
- `iwr-hdmi-sim` writes the scene into `/dev/video20` at 60 fps;
- `iwr-capture-probe v4l2 capture` reads it back through `V4l2Source` (release builds in both cases);
- the simulator logs every frame's `CLOCK_MONOTONIC` time right after `write()` returns: `tick`, and `line_shown` when a new line starts.

```sh
CARGO_TARGET_DIR=… nix develop -c cargo build --release -p iwr-capture-probe -p iwr-hdmi-sim
cp <target>/release/{iwr-hdmi-sim,iwr-capture-probe} .cache/vm/kde/bin/
scripts/vm/kde/run.sh build && scripts/vm/kde/run.sh start && scripts/vm/kde/run.sh wait
scripts/vm/kde/run.sh ssh 'bash /repo/scripts/vm/kde/capture-card.sh /tmp/cc'
scripts/vm/kde/run.sh fetch /tmp/cc .cache/vm/kde/out/capture-card
IWR_BIN=<target>/release nix develop -c scripts/vm/kde/capture-card-compare.sh .cache/vm/kde/out/capture-card
IWR_BIN=<target>/release nix develop -c scripts/vm/kde/capture-card-collect.sh .cache/vm/kde/out/capture-card
```

`capture-card-collect.sh` writes [`capture-card-results.json`](../verification/phase2/capture-card/capture-card-results.json) (one row per run), each run's probe summary and simulator log, and the frames below.

The simulator held 60.04–60.14 fps with 0 late frames in every run. Making a frame took a median of 0.2–1.1 ms for raw formats: only the tick band is re-encoded. MJPEG took 38–42 ms, with six workers. The guest's load average was 0.2–2.3 during the runs.

The ABI check: the C program in [`capture-card-abi.c`](../verification/phase2/capture-card/capture-card-abi.c) was built with `nix develop -c cc` against the dev shell's `linux/videodev2.h`, and its output is in [`capture-card-abi.txt`](../verification/phase2/capture-card/capture-card-abi.txt). `sys.rs`'s tests assert the same 40 sizes and offsets and 15 ioctl numbers.

## Results

### v4l2loopback behaviour

| Observation | Evidence |
|---|---|
| Before a writer: capabilities `video-output`, no capture formats. `V4l2Source::start` refuses with `Unsupported`. | [`capture-card-vm-info-before-writer.json`](../verification/phase2/capture-card/capture-card-vm-info-before-writer.json) |
| With a writer: `video-capture` only, one format (the writer's), 1920×1080, one interval (1/60). `choose_format` picks it, "raw YUYV reaches 60.0 fps". | [`capture-card-vm-info-yuyv-writer.json`](../verification/phase2/capture-card/capture-card-vm-info-yuyv-writer.json), [`…-mjpeg-writer.json`](../verification/phase2/capture-card/capture-card-vm-info-mjpeg-writer.json) |
| The writer set colorspace REC709, `ycbcr_enc` 709 and `quantization` LIM. The reader sees colorspace 3, but `ycbcr_enc` 0 and `quantization` 0 (Default). Default rules still give BT.709, limited. A full-range source cannot be signalled through v4l2loopback. | same files; the range runs below |
| Timestamps: `monotonic/eof` on every buffer. The capture thread had each buffer 0.03–0.08 ms (median) after its timestamp. Sequence gaps: 0. | `timestamp_flags`, `dequeue_lag_ms`, `sequence_gaps` in the results |

### Cost per 1080p frame (VM, release build)

Medians and p95 over 600 frames, from the latency runs, where every frame was converted:

| Format | Signature | Conversion to BGRA | Total for a changed frame | For an unchanged frame |
|---|---|---|---|---|
| YUYV | 0.34 ms | 2.92 / 4.12 ms | ≈ 3.3 ms | 0.3 ms (signature only) |
| NV12 | 0.36 ms | 2.75 / 3.23 ms | ≈ 3.1 ms | 0.4 ms |
| MJPEG (q85, 118 KB) | 0.49 ms | decode + convert 6.23 / 7.85 ms | ≈ 6.7 ms | ≈ 6.7 ms (it must be decoded first) |
| MJPEG without Huffman tables | 0.50 ms | 6.39 / 9.60 ms | ≈ 6.9 ms | ≈ 6.9 ms |

Unchanged raw frames are almost free. At max_fps 10, an MJPEG card costs about 7 ms × 10 = 7% of one core.

### Latency: tick on the "wire" to frame returned

The simulator draws its frame number in the `iwr-stimulus` tick strip. The probe decodes it from every returned frame and subtracts the simulator's `write()` time; both are on the guest's `CLOCK_MONOTONIC`. The probe ran at `--max-fps 60` (every frame examined) and at `--max-fps 10`.

| Run | Frames | p50 | p95 | max |
|---|---|---|---|---|
| YUYV, max_fps 60 | 599 | 4.29 ms | 7.84 ms | 37.7 ms |
| NV12, max_fps 60 | 601 | 3.90 ms | 5.10 ms | 18.9 ms |
| MJPEG, max_fps 60 | 601 | 7.20 ms | 9.33 ms | 27.1 ms |
| MJPEG without Huffman tables, max_fps 60 | 600 | 7.45 ms | 15.22 ms | 42.6 ms |
| YUYV, max_fps 10 (500 skipped unseen, 101 examined) | 101 | 3.86 ms | 5.43 ms | 13.6 ms |

All 600 ticks were seen in each 60 fps run (`distinct_ticks_seen` equals `frames`). The latency is the conversion plus scheduling: with the timestamp-based cap, a frame due for examination waits a median of 0.03–0.07 ms in the slot (`wait_ms`).

What a real card adds on top is not measured here: its internal delay and the USB transfer, for UVC typically one to a few frames.

### Change detection and the threshold

**Noise.** These runs show a still picture, with the threshold at 0 so that every examined frame is compared with the one before. 30 fps, 8 s, about 240 frames.

| Source | Largest cell-mean change between frames (count of frames) | Largest pixel change | Mean pixel change |
|---|---|---|---|
| YUYV, NV12 | 0 (all) | 0 | 0 |
| MJPEG q85 ±6, ±2 dither | 2 (214), 3 (25) | 79 | 0.72 |
| MJPEG, no Huffman tables | 2 (214), 3 (26) | 79 | 0.72 |
| MJPEG q60 ±15, ±4 dither ("harsh") | 3 (24), 4 (133), 5 (74), 6 (9) | 138 | 1.31 |

Real HDMI is digital, so a still screen gives identical pixels before the card encodes them. The quality jitter and dither stand in for a card's rate control and dithering; how noisy real cards are is not measured.

**Lines.** These runs advance a line every 2 s with no tick strip, use the default threshold, read at max_fps 30, and last 21 s. A line counts when it was shown during the capture and at least 0.5 s before its end. Every changed frame after the first one is attributed to the latest line shown before it: the first is that line's detection, and any others are false changes.

| Run | Lines | Detected | False changes | Line → frame p50 / max | Smallest cell change on a line change | Largest cell change judged unchanged |
|---|---|---|---|---|---|---|
| YUYV, visual novel | 10 | 10 | 0 | 4.2 / 7.8 ms | 74 | 0 |
| NV12, visual novel | 10 | 10 | 0 | 4.8 / 6.6 ms | 74 | 0 |
| MJPEG, visual novel | 10 | 10 | 0 | 24.5 / 26.2 ms* | 86 | 3 |
| MJPEG without Huffman tables | 10 | 10 | 0 | 23.9 / 25.1 ms* | 86 | 3 |
| MJPEG harsh | 10 | 10 | 0 | 6.2 / 8.8 ms | 84 | 7 |
| MJPEG, rhythm-game lyrics | 6 | 6 | 0 | 7.6 / 8.9 ms | 99 | 3 |

\* In these two runs each line's first frame fell on a frame the 30 fps cap skipped. The next frame, 16.7 ms later, was the first examined: the returned frame's buffer timestamp is 16.6 ms after the line. Whether a line lands on a skipped frame depends only on its phase.

**Threshold: 12** (`ChangeConfig::default()`):
- The worst noise measured moved a cell mean by 7, with the harsh encoder, relative to the last returned frame. 12 is 1.7× that, and 4× the default MJPEG's 3.
- Every line change moved some cell by 74 or more, so 12 is at least 6× below that.
- The unit test's 6×12 px glyph, white on dark, is detected (`noise_is_not_a_change_but_a_glyph_is`).
- Low-contrast text changing in a small area could fall under it. `V4l2Options::change` sets the threshold per session.

### Picture fidelity against the simulator's own render

These are the first frames returned, compared with the simulator's RGB render of the same scene ([`capture-card-reference-compare.json`](../verification/phase2/capture-card/capture-card-reference-compare.json)). Runs with the tick strip are compared below it. The table shows pixels whose channels differ by more than 2, 8 and 24 levels, out of 2,073,600:

| Source | > 2 | > 8 | > 24 |
|---|---|---|---|
| YUYV (4:2:2) | 8,839 (0.43%) | 3,406 (0.16%) | 372 |
| NV12 (4:2:0) | 18,229 (0.88%) | 11,902 (0.57%) | 859 |
| MJPEG q85 | 62,326 (3.0%) | 9,910 (0.48%) | 80 |
| MJPEG harsh | 224,520 (10.8%) | 39,245 (1.9%) | 3,488 |
| YUYV, full-range source, `--range full` | 8,954 | 3,491 | 376 |
| YUYV, full-range source, read as limited | 2,069,123 (99.8%) | 1,455,858 (70%) | 870 |

For the raw formats, every pixel off by more than 2 lies inside the bounding box of the drawn content (x 92–1828, y 108–1029), and only 0.16–0.57% of pixels are off by more than 8. That fits chroma subsampling at hard edges: text, box borders, the moon and the buildings. The last two rows show why the range matters, and that `ColorOverride` fixes it.

### Frames to look at

Each one was looked at.

| File | What it shows |
|---|---|
| [`capture-card-01-reference-vn-row0.png`](../verification/phase2/capture-card/capture-card-01-reference-vn-row0.png) | The simulator's own RGB render of line 0: speaker 葵, "雨がやっと止んだね。川沿いを歩いて帰ろうか？". The reference for the comparisons. |
| [`capture-card-02-yuyv-vn-row0-with-ticks.png`](../verification/phase2/capture-card/capture-card-02-yuyv-vn-row0-with-ticks.png) | The same scene read back through v4l2loopback as YUYV, with the tick strip at the top left: red guard, 16 bits, green guard. Colours and text match the reference. |
| [`capture-card-03-nv12-vn-row0-with-ticks.png`](../verification/phase2/capture-card/capture-card-03-nv12-vn-row0-with-ticks.png) | The same as NV12. |
| [`capture-card-04-mjpeg-vn-row1.png`](../verification/phase2/capture-card/capture-card-04-mjpeg-vn-row1.png) | The MJPEG change run's first changed frame: line 1 (陽斗, "いいね。でも、その前に駅前の本屋に寄りたい。"). |
| [`capture-card-05-mjpeg-no-huffman-vn-row1.png`](../verification/phase2/capture-card/capture-card-05-mjpeg-no-huffman-vn-row1.png) | The same frame number from the run whose JPEGs had their Huffman tables removed. It is byte-identical to 04 (`cmp`): the default tables decode it exactly. |
| [`capture-card-06-mjpeg-rhythm-row1.png`](../verification/phase2/capture-card/capture-card-06-mjpeg-rhythm-row1.png) | The rhythm-game screen after a lyric change: current lyric "マイクを握れば俺たちは自由", next lyric "止まらない鼓動を刻め". |
| [`capture-card-07-mjpeg-harsh-vn-row0.png`](../verification/phase2/capture-card/capture-card-07-mjpeg-harsh-vn-row0.png) | The harsh encoder (quality 45–75, ±4 dither): faint grain on flat areas, text intact. |
| [`capture-card-08-full-range-read-as-full.png`](../verification/phase2/capture-card/capture-card-08-full-range-read-as-full.png) | A full-range source read with `--range full`: matches the reference. |
| [`capture-card-09-full-range-read-as-limited.png`](../verification/phase2/capture-card/capture-card-09-full-range-read-as-limited.png) | The same source read with the default (limited): crushed blacks (darker buildings and dialogue box) and a brighter moon. |

### Safety checks

[`capture-card-host-safety.txt`](../verification/phase2/capture-card/capture-card-host-safety.txt) records these, on the host:
- `v4l2 list` lists the webcam from sysfs without opening it: `uvcvideo`, `046d:085c`, 480 Mbit/s, index 0 and 1.
- The probe refuses `/dev/video0`, `/dev/video1`, `video1` and the name `C922`, which resolves to video0, before opening anything.
- It refuses to run at all in the live session environment.

The simulator writes only to v4l2loopback nodes and also refuses video0 and video1.

## Not verified

- **Real hardware.** Since tested once with a real card, a MACROSILICON MS2109 USB 2 stick on a Fedora KDE desktop: it negotiated MJPEG 1080p60 and gave the Switch's picture, after a USB autosuspend fix. The Switch's game picture came through, so its HDMI carried no HDCP. Still not measured:
  - USB transfer and the card's internal delay;
  - real MJPEG noise and quality (the threshold margin rests on the simulator's model);
  - unplug in the middle of a stream (the `ENODEV` → `Stopped` path is untested);
  - UVC's start-of-exposure timestamps;
  - drivers that report stepwise sizes or no frame rates (handled in code and unit-tested only).
- **HDCP.** A source that enables HDCP gives a black or "no signal" picture on compliant cards. The Switch sent the console game without it to the MS2109 stick; other games and the HOME menu were not checked.
- **Passthrough cards**, multi-planar-only devices (`VIDEO_CAPTURE_MPLANE`, used by some SoC HDMI bridges) and RGB formats (`RGB3`/`BGR3`) are not supported or not tested. `choose_format` rejects devices that offer only these.
- **Interlaced and other timings** (1080i, 720p, 4K) were not tested. The negotiation picks the largest size up to 1080p.
- **Full-range sources** cannot be detected through v4l2loopback (the quantization field is dropped). A real UVC driver may report them; until then a full-range card needs `ColorOverride`.
- **OCR and translation** of these frames are not covered here. The pipeline integration (`--capture card:`) is the lead's part.

## Hardware notes

- **Two ways to connect:**
  - **Passthrough card:** console → card's HDMI in → card's HDMI out → TV, and USB to the PC. The TV gets the picture with no added delay.
  - **Splitter plus capture stick:** console → HDMI splitter → TV and an MS2109/MS2130-class UVC stick. The splitter must not enforce HDCP towards the stick.
- **Linux:** any UVC (USB Video Class) card works with the in-kernel `uvcvideo`, no driver needed. `iwr-capture-probe v4l2 list` shows `driver: uvcvideo`, the USB id and the link speed without opening anything. Cards that need a vendor driver are not UVC and are not supported.
- **USB 2 vs USB 3:** an MS2109 stick on USB 2 (480 Mbit/s) cannot carry raw 1080p60; it offers YUYV 1080p at 5–10 fps and MJPEG 1080p30, so `choose_format` takes MJPEG. MS2130 sticks and Cam Link-class cards on USB 3 (5000 Mbit/s) offer raw 1080p60, so NV12 or YUYV is used. Raw costs less CPU here (3 ms against 7 ms a frame) and has no compression artefacts.
- **Permissions:** `/dev/videoN` belongs to the `video` group. On desktop distributions the logged-in user usually gets a seat ACL (`uaccess`). Without either, `start` fails with `PermissionDenied`.
- **Choosing the node:** UVC registers a capture node and a metadata node, and the numbers shift on replug. Select by name (`"USB3 Video"`) or by the `/dev/v4l/by-id/…-video-index0` link, which stays the same across reboots and replugs into the same port.
