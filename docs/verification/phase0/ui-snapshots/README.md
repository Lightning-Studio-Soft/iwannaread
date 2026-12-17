# Translation panel rendered headlessly on Linux, macOS and Windows

`crates/ui/tests/snapshots.rs` renders the real panel (`iwr_ui::panel`) over a visual-novel-like scene, in Reading and Arrange modes. It uses iced_test's headless renderer from the same playtron-os iced and wgpu forks the overlay uses. No window is opened and no screen is captured, so it is safe on any machine, including a Mac.

| Folder | Machine | wgpu backend | Run |
|---|---|---|---|
| `linux/` | Workstation, AMD Radeon 8060S (RADV) | Vulkan | `nix develop -c env ICED_TEST_BACKEND=wgpu IWR_SNAPSHOT_DIR=$PWD/docs/verification/phase0/ui-snapshots/linux cargo test -p iwr-ui --test snapshots` |
| `macos/` | A Mac: Apple silicon, macOS 26.6, natively over SSH | Metal 4 | `docs/verification/phase0/ci/macos-native.txt` (the script is in that log's header) |
| `windows-wine/` | `x86_64-pc-windows-gnu` test binary under Wine 11 on the workstation | Wine's Vulkan → the same Radeon | `nix develop .#windows -c env ICED_TEST_BACKEND=wgpu IWR_SNAPSHOT_DIR=… cargo test --target x86_64-pc-windows-gnu -p iwr-ui --test snapshots` |

Each folder has `panel-{reading,arrange}-{wgpu,tiny-skia}.png`, at 1920x1080 (960x540 logical, scale 2). Every image was inspected by eye.

## Cross-platform agreement

From `comparison.md` (ImageMagick `compare`):

| Snapshot | Linux vs macOS (RMSE, pixels >3% off) | Linux vs Windows under Wine (RMSE, pixels >3% off) |
|---|---|---|
| `panel-reading-wgpu` | 0.00128964, 0 | 0, 0 |
| `panel-arrange-wgpu` | 0.00128751, 0 | 0, 0 |
| `panel-reading-tiny-skia` | 0, 0 | 0, 0 |
| `panel-arrange-tiny-skia` | 0, 0 | 0, 0 |

- **tiny-skia** (CPU) is byte-identical on all three platforms.
- **wgpu on Metal (M5)** differs from Vulkan (Radeon) by RMSE 0.13%, and no pixel is off by more than 3%: GPU rounding only.
- **wgpu under Wine** reaches the same Radeon through Wine's Vulkan, so it is identical to Linux. It does not test native DX12; that is Phase 3.

`platforms-arrange-wgpu.png` shows the three wgpu renders side by side.

## Finding

At 130 px tall, the panel's second line of text spilled past its bottom edge (the first Linux render). The snapshot now uses 150 px. The real panel needs auto-fit, or at least clipping, which the design report already assigns to Cover mode in Phase 2.
