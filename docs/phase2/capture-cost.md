# Capture cost: one read out of the compositor's buffer

Two copies were left after the second review round (the review of 2026-12-01, not published): the portal copied each frame whole out of the PipeWire buffer and then copied its crop again, and the window/output path read the shm buffer whole and then undid a rotated output's transform in a second, scattered pass. Both now read the buffer once, and only the part they need.

## What changed

- **Window and output capture** (`crates/capture/src/linux/ext_capture.rs`, `wl.rs`). The shm memfd is mapped read-only (`ShmBuffer::bytes`) and sealed against shrinking, so a buggy compositor can't make reads fault. `complete()` builds the frame's fields first. A window region whose part of the window has no damage is never read. Otherwise `Transform::read_region` reads the buffer once into a pooled buffer, with the transform undone and only the region read. Before, the path was a pread of the whole buffer, then `Transform::upright` into a second buffer, then `Frame::crop` into a third.
- **The fused kernel** (`Transform::apply_region_into`, `crates/capture/src/frame.rs`). Output pixel (x, y) comes from an affine source offset `base + x*step_x + y*step_y`. When rows stay rows (`Normal`, `Flipped180`) each output row is one `copy_from_slice`. When they are reversed (`Rot180`, `Flipped`) each row is copied once, in reverse. When the axes swap (the four 90/270 transforms) the output is walked in 128×128 tiles. Tile sizes 16, 32, 64, 128 and 256 were timed on 1080p and 4K; 128 was best or tied at both. That loop reads pixels through a raw pointer: every offset is a source pixel's, and the asserts at the top check the bounds.
- **Portal** (`pw.rs`, `portal.rs`). `copy_buffer` copies only the stream's `SPA_META_VideoCrop` (`effective_crop`, the rule `View` already used) straight from the mapped buffer into a buffer from the stream thread's `FramePool`. `PortalCapture::convert` builds the frame with `Frame::cropped`, the metadata half of `Frame::crop`. `deliver` hands the frame it replaces back with `PwStream::recycle`, and merged buffers go back to the pool. Before, every buffer was a fresh `Vec` of the whole frame, plus a second `Vec` for the crop.

## Numbers

`crates/capture/examples/capture_cost.rs` times each path both ways. `before` reproduces the old steps with the crate's public API (pread, `upright`, `crop`; the portal's whole-buffer copy and then the crop). `after` runs the new steps. Every case runs at 1080p and 4K, under all 8 `wl_output` transforms, with and without a crop (a dialogue-box region: 80 % wide, the bottom quarter). Each case runs before and after back to back, and the example asserts that both give the same pixels. A memfd stands in for the shm buffer and a mapping of it for the PipeWire buffer. Figures are the median µs per frame over 40 frames, after 4 warm-up frames.

```sh
nix develop -c cargo build --release -p iwr-capture --example capture_cost
cat /proc/loadavg; TMPDIR=$PWD/.cache/tmp taskset -c 0-3 target/release/examples/capture_cost --frames 40
```

**The machine was very busy.** The load average was 120 on 32 threads during the paired run (`after.txt`), and medians moved 2–3× between runs; the p90 column is in the files. So compare the two rows of one case, which ran seconds apart, more than any figure on its own. The baseline binary, built from `ebd0d3f6` with only the `before` rows (`before.txt`), ran at a load of 36. Its figures are the fairest "before": 1080p `Rot90` 3.8 ms, 4K `Rot90` 13.2 ms, 1080p unrotated 0.59 ms.

Median µs per frame, before → after (from `after.txt`, load 120):

| case | 1080p | 4K |
|---|---:|---:|
| window, `Normal`, whole | 611 → 655 | 3 515 → 3 517 |
| window, `Normal`, region | 569 → 31 | 6 849 → 473 |
| window, `Rot90`, whole | 12 964 → 3 739 | 19 728 → 11 379 |
| window, `Rot270`, whole | 17 075 → 2 075 | 18 018 → 13 729 |
| window, `Flipped90`, whole | 8 782 → 5 864 | 19 496 → 14 572 |
| window, `Flipped270`, whole | 5 742 → 3 035 | 23 062 → 14 935 |
| window, `Rot180`, whole | 4 573 → 1 727 | 14 786 → 10 127 |
| window, `Flipped`, whole | 9 520 → 2 891 | 16 376 → 4 159 |
| window, `Flipped180`, whole | 12 956 → 3 569 | 21 736 → 6 843 |
| window, `Rot90`, region | 7 691 → 346 | 40 219 → 5 119 |
| window, `Flipped180`, region | 5 856 → 31 | 21 835 → 920 |
| portal, whole | 266 → 649 | 7 433 → 5 894 |
| portal, crop | 438 → 32 | 6 188 → 460 |

Bytes allocated per frame, steady state:

| case | before | after |
|---|---:|---:|
| window, any transform, whole | 80 | 120 |
| window, region (1080p / 4K) | 1 659 064 / 6 635 704 | 224 |
| portal, whole (1080p / 4K) | 8 294 464 / 33 177 664 | 120 |
| portal, crop (1080p / 4K) | 9 953 448 / 39 813 288 | 184 |

The 120–224 bytes are the frame's damage list and similar bookkeeping, not pixels.

What the numbers say:
- **A rotated output costs one pass now.** The pread pass is gone (0.6 ms at 1080p, 3.5 ms at 4K), so every transform is cheaper than before in the same run. Flips that keep or reverse rows run at close to copy speed (4K `Flipped` 4.2 ms against 16.4 ms). The four axis-swapping transforms still cost about 3× a plain copy at 1080p (2–6 ms under this load, against 3.8 ms before in the quieter baseline run). The scattered write is the floor for scalar code; SIMD 4×4 transposes would be the next step (Next, below).
- **A crop costs only the crop.** A window region and a portal crop are read straight out of the buffer: 1080p 0.57 → 0.03 ms (window, `Normal`) and 0.44 → 0.03 ms (portal), and no pixel allocation at all.
- **An uncropped, unrotated frame is still one copy** (window 0.6 ms, portal 0.3–0.6 ms at 1080p), as it must be without zero-copy. The portal's whole-frame row went from 266 to 649 µs in the paired run. That is load noise: both versions make the same single copy, the new one into a reused buffer. In the 4K row the new path is faster.

## Zero-copy portal frames: not done

Handing out frames that point into the mapped `pw_buffer`, and queueing the buffer back when the last frame drops, is not provably safe here:
- **The mapping can go away under a live frame.** `pw_stream` unmaps and frees buffers when the producer renegotiates (a resized window gets a new format and new buffers) and when the stream disconnects (`PortalCapture::stop`, `Drop`). The pipeline keeps frames past both: `prev`, the source's own `last` for idle repeats, area-mode copies, the mirror. A frame read after that is a use-after-unmap. Holding the buffer doesn't prevent it, because the stream decides when buffers are removed. Making it safe would mean copying every live frame out inside the `remove_buffer` callback, on the PipeWire thread, while consumers may be reading it.
- **Queueing back must happen on the stream's loop thread** (`pw_stream` is not thread-safe, and ours runs a plain `MainLoop`). Frames drop on consumer threads, so every drop would need a channel back to the loop and a wakeup.
- **It would starve the producer.** We ask for 2–16 buffers but the producer chooses how many. KWin's window streams run with a handful, and the source's `last` plus the pipeline's `prev` and current frame would hold most of them for as long as the game shows one line. The stream would then stall exactly while text is on screen.
- **`FrameData` is a `Vec`** (`Arc<Vec<u8>>`, with `into_vec` and the pool built on it). Foreign memory would need a second backing type throughout the crate.
- **The gain is small** now that the crop is read directly. A whole 1080p frame is a single 0.3–0.6 ms copy into a reused buffer, and a crop is 0.03 ms.

So the portal makes one copy, of the crop only, and holds no PipeWire buffer past `on_process`.

## Tests

- `crates/capture/src/frame.rs`. `a_fused_region_read_equals_transform_then_crop`: all 8 transforms on 8 sizes (1×1, 1×7, 7×1, 5×3, 37×23, 33×65, 64×31, 97×70) and 3 strides (tight, +4, +28 bytes). Seven crops each (whole, inner, past the edge, one pixel, one row, one column, wholly outside), compared with `Transform::apply` followed by `Frame::crop`. `a_fused_read_of_a_big_rotated_frame_matches`: 301×203 with a 64-byte pad, many tiles and ragged last ones. `a_crop_outside_the_image_is_refused`. `cropped_with_the_crops_pixels_is_crop` checks damage and geometry.
- `crates/capture/src/linux/pw.rs` (`copy_buffer_tests`). Padded rows at odd sizes. `copies_only_the_crop_into_the_buffer_it_is_given`: one `take` of exactly the crop's size, and the frame's data is that buffer. A stride shorter than a row is refused. The meta test now checks that only the crop is copied.
- `crates/capture/tests/copies.rs`, bounds raised. A cropped window frame under every transform, a rotated frame under every transform, and portal frames with and without a crop (consumer holding 0–2 frames) each allocate **under 4 KB a frame**: no pixels. Before, a crop allocated its whole size, and the portal 8.3 MB a frame. `the_pixels_are_the_same_as_before` compares the fused read with the old transform for all 8 transforms, odd sizes and padded strides, with and without a crop.
- Miri on the unsafe code (`miri.txt` in the evidence): `nix develop .#nightly -c cargo miri test -p iwr-capture --lib -- copy_buffer a_fused_read_of_a_big a_crop_outside`, 9 passed (the fused 301×203 read under all 8 transforms and every `copy_buffer` test).

## Live checks

Evidence is in [`docs/verification/phase2/capture-cost/`](../verification/phase2/capture-cost/).

**ext capture of a rotated output, nested sway** (display 266): `scripts/e2e/capture-rotated.sh 266 docs/verification/phase2/capture-cost`, 32/32 checks pass (`rotated-results.json`, `rotated-log.txt`). For each sway transform (`normal`, `90`, `180`, `270`, `flipped`, `flipped-90`, `flipped-180`, `flipped-270`; together they reach the client as all 8 `wl_output` values 0–7) it checks three things. The output frame is pixel-identical to grim's screenshot (`differing: 0` of 1 024 000 pixels; grim undoes the transform with its own code). The frame is upright without grim's help: the 4 transforms that keep the output 1280×800 give exactly the `normal` frame, and the 4 that turn it give exactly the `90` frame (800×1280). And the reported `last_transform` is the expected value. sway's angles are clockwise, so sway `90` arrives as `WL_OUTPUT_TRANSFORM_270`. The first run failed those 4 checks for the turned transforms because the script expected sway `90` to arrive as 1; its frames matched grim and each other then too, and the script was corrected. A window region (557×313) read on the turned output equals the same rectangle cut out of a whole-window frame (`differing: 0`).
- [`rotated-06-flipped-90-frame.png`](../verification/phase2/capture-cost/rotated-06-flipped-90-frame.png): the frame under sway `flipped-90` (`WL_OUTPUT_TRANSFORM_FLIPPED_270`). The game stands upright in an 800×1280 frame, and its title, its text 「ROTATED OUTPUT: 回転した出力 ABC 123」 and the dialogue box read normally, not mirrored. The JSON files show it equals grim's screenshot and the `90` frame pixel for pixel.
- [`rotated-21-window-region.png`](../verification/phase2/capture-cost/rotated-21-window-region.png): the window region, the dialogue box's part of the window.

**Portal, KDE** (display 265): `scripts/e2e/capture-portal.sh 265 <out>`. All 16 checks pass (`portal-kde-results.json`, `portal-kde-log.txt`). Run 1: 177 frames through the picker, every change covered by damage, and the last frame found in a screenshot exactly where its geometry says (NCC 0.982). Run 2: 104 frames after a restore with the token, with the overlay on screen. `ref_diff_max == 0` there means every frame matches run 1's last frame pixel for pixel outside the animated strip, so no overlay pixel reached them.
- [`portal-kde-07-run2-frame-with-overlay.png`](../verification/phase2/capture-cost/portal-kde-07-run2-frame-with-overlay.png): a run-2 window frame (800×536, with KWin's title bar). The game's text 「PORTAL CAPTURE TEST (KDE)」 and its tick strip are intact, and the overlay drawn over the game on screen is absent.
- KWin's streams carry **no `SPA_META_VideoCrop`** (`buffers_with_crop: 0`). So the live run exercised the whole-buffer copy into pooled buffers (47 merges in run 2), not the crop copy. The crop copy is covered by the unit tests and Miri above. No producer that sends crop metadata was run.

## Not covered

- The crop copy against a live producer that sends crop metadata.
- Timing on a quiet machine: every figure above was taken at a load of 36–120.
