# iced fork
Read before working on UI code on the playtron-os `iced` / `iced_layershell` forks, shaders, or iced_test snapshots.

## iced fork gotchas

- **Never show video as `image::Handle`s.** The fork uploads an image over 2 MiB on a worker thread and draws nothing for it until the upload is done, then keeps each drawn image 60 more frames (its eviction grace). A new 1080p handle per frame left the mirror blank most of the time, and by the code keeps up to 60 textures of 16 MiB. Use the shader picture (`crates/app/src/picture.rs`): one texture written in place.
- **WGSL reserved words** (`smooth`, among many) fail only at the first draw, which then panics and stops the window drawing. Validate every shader in a unit test with `iced::wgpu::naga` (`picture::tests`).
- `stack` sizes itself to its **first** layer. Put the background or backplate first.
- **A zero-width `Space` adds no height in a `row`** (and a zero-height one adds no width in a `column`). A minimum-height spacer must be at least 1 px wide: `Space::new().width(1.0).height(min)`.
- `container(..).center(len)` sets **both** width and height to `len`. Use `center_x`/`center_y` for a non-square box.
- `Border { .. }` literals need `..Border::default()`; the fork has extra fields. `button::Status` has a `Focused` variant.
- The daemon (`iced_layershell::daemon`) draws every window transparent, so the settings sheet paints its own opaque background. `.theme(|state, id| …)` gives each window its own iced theme (the sheet gets the chosen colour theme), and `.style` receives that window's theme.
- `window::Event::Opened { size }` gives the initial size; `Resized` gives only later changes.
- Measure text the way widgets lay it out with `iced::advanced::graphics::text::Paragraph::with_text` (feature `advanced`). It uses the global font system: in tests, load the fonts into `font_system()` before measuring, because the simulator loads them later.
- The image widget needs `image-without-codecs` (or `image`) on iced; decode PNGs with the `image` crate.
- The fork's layer-shell settings can request KWin blur (`blur`, `blur_radius`, …), which is useful for Phase 2's frosted backplate.
- **Never use `ICED_BACKEND=tiny-skia` for the overlay.** softbuffer presents without alpha, so the transparent overlay paints the game black.
- Never push to the playtron-os forks; patches and vendored copies: AGENTS.md "Rules for every task".

## iced_test snapshots

- `Snapshot` gives pixels only through `matches_image(path)`, which writes the PNG when none exists: delete it, call that, then read the PNG back. The default scale factor is 2.0 (`Simulator::scale_factor` changes it). Never put a dot in a snapshot name: `matches_image` reads `x-1.5x` as `x-1` plus an extension.
- **Never `oxipng` a golden** (`*/tests/golden/`). `matches_image` compares the PNG's raw decoded frame with RGBA bytes, so a re-encode to RGB or a palette fails every comparison.
- Runs:
  ```sh
  ICED_TEST_BACKEND=wgpu IWR_SNAPSHOT_DIR=$PWD/target/ui-snapshots nix develop -c cargo test -p iwr-ui --test snapshots   # headless panel render (also tiny-skia)
  ICED_TEST_BACKEND=tiny-skia nix develop -c cargo test -p iwr-ui --test snapshots   # pixel-exact golden check (crates/ui/tests/golden), same on every OS
  ICED_TEST_BACKEND=tiny-skia nix develop -c cargo test -p iwannaread sheet_in_every_theme   # the settings sheet in every theme (crates/app/tests/golden)
  ```
- On the Mac, fonts for the snapshot test are in `~/iwannaread-phase0/.fonts` (agent-notes/machines.md "Mac test machine").
