# Pictures and the film for the README and the guide

Real runs of iwannaread on the project's own test game (`iwr-novel`, the mini visual novel in
`tools/minigames`) in a nested headless sway at 1280x800, the game fullscreen. Nothing is staged or
edited: the GIF is the compositor's output recorded in real time (not sped up, no text added), and each
screenshot is one frame grabbed with `grim`. Taken 2026-12-05 on the dev machine (AMD Radeon 8060S,
Vulkan) with the release build of `lane/media`. No commercial game, no account, key or token is in
any of them; the models folder held only what each picture needs, and Hugging Face was signed out.

| File | Shows | Engine |
|---|---|---|
| `demo.gif` | 15 s, 960 px wide: the novel's title card, then three lines, the translation bar filling in as each line is read | Local AI, run by iwannaread: Gemma 4 12B (`gemma-4-12b-it-qat-q4_0.gguf`, pinned in `crates/local-ai/data/models.toml`) on the GPU; about 1.2-1.4 s a line |
| `setup.png` | The first-run setup's engine step: Built in, Local AI, Online AI | none chosen yet (Built in is the default) |
| `local-ai.png` | Settings, Local AI: Gemma 4 12B in use, "Recommended for this PC" | Local AI, Gemma 4 12B |
| `arrange.png` | Arrange mode: the bar held mid-drag, with its toolbar | built-in (OPUS-MT) |

The store pictures in `packaging/screenshots` (`01-novel-bar.png`, `02-novel-inplace.png`, `03-rhythm-inplace.png`, retaken 2026-12-05) are the same kind of run on the same three scenes, translated by **Local AI, Gemma 4 12B** (the first set used the built-in engine). Command: `IWR_MODELS_DIR=<folder with the OCR models and the 12B file> scripts/packaging/screenshots.sh --engine local-ai all <out>`; `--engine built-in` (the default) gives the offline translator.

Translations shown: `01` "Blaming it on a cat again... So, what about that letter?"; `02` "The address only says 'To the Lighthouse Keeper.'" (in double quotes in the picture); `03` "The neon lights glow after school..." with "After school, the neon glows, Turn it up even more!" (an em dash and quotes in the picture) as the next lyric.

## Redo them

```sh
cargo build --release -p iwannaread -p iwr-minigames --bins && cargo build -p iwr-wl-input
nix develop -c bash scripts/packaging/media.sh demo 336 out      # out/demo-raw.mkv, plus the logs and the translations
scripts/packaging/media.sh gif out/demo-raw.mkv docs/media/demo.gif   # ffmpeg: 12.5 fps, 960 px, one 256-colour palette
nix develop -c bash scripts/packaging/media.sh setup 337 out     # out/setup-engine.png
nix develop -c bash scripts/packaging/media.sh local-ai 338 out  # out/local-ai.png
nix develop -c bash scripts/packaging/media.sh arrange 339 out   # out/arrange.png
oxipng -o 4 --strip safe docs/media/*.png
```

The GIF's pipeline log lines (what Gemma wrote for each line) are in `out/demo-translations.jsonl`.

## The film and the loop

| File | Shows |
|---|---|
| `iwannaread-film.mp4` | 1:13, 1280x720 at 30 fps, H.264 and AAC, with sound. A Japanese line turning into English, the title, then eight short scenes: the bar under each line as it appears; the translation drawn right over the text; a rhythm game's song lyrics; moving the bar with Arrange; Settings, Local AI with "Recommended for this PC"; a console through a capture card, in the app's mirror window; the phone view beside the PC; Spanish. An end card. Sped up and cut. |
| `iwannaread-loop.webp` | 10 s, 800x450, loops: the novel's first two lines in real time, straight from one recording (no captions, nothing that needs sound), the last 0.6 s dissolving into the first. |
| `film-preview/` | The contact sheet (a frame every 2 s) and three frames, for the pull request. |

**Honest by construction.** Every translation on screen is what the app wrote in that take: Local AI, run by iwannaread, Gemma 4 12B (`gemma-4-12b-it-qat-q4_0.gguf`) through llama.cpp on the GPU, about 1.5 s a line while the machine was loaded (load average 17-95 over the takes, saved beside each recording). Waits are cut or sped up (a "» N×" badge shows speed-ups), nothing on screen is edited. The captions, title and end card are added in the edit, in iwannaread's Midnight theme and Noto Sans CJK; the music and sounds are synthesised for the film from code (no samples). The games are the project's own (`iwr-novel`, `iwr-rhythm`). The "console" is `iwr-rhythm` recorded alone at 1920x1080 and played to the app as a capture card (`--capture card:frames:<folder>`): the card path is real, the card is simulated. The phone is iwannaread's phone view in a headless Chromium on 127.0.0.1. Made 2026-12-17 on the dev machine (AMD Radeon 8060S, Vulkan) in a nested headless sway at 2560x1440, scale 2.

Checked: every scene, every cut (three frames either side) and a frame every half second, looked at; loudness -14 LUFS, true peak -1.5 dBTP (the 720p file -14.1 LUFS, -1.1 dBTP); a frame every half second OCR'd for paths, names, hosts and keys (none).

### Remake it

```sh
cargo build --release -p iwannaread -p iwr-minigames --bins && cargo build -p iwr-wl-input
# each take: the recording, the pipeline log (every translation), marks and load averages in <out>
IWR_MEDIA_SRC=.cache/models nix develop -c bash scripts/packaging/film.sh novel 340 <out>       # also inplace, rhythm, arrange, settings, spanish, phone
FILM_CONSOLE_GAME=rhythm nix develop -c bash scripts/packaging/film.sh console 341 <out>   # then its frames to a folder (1920x1080 JPEGs)
FILM_FRAMES=<folder> nix develop -c bash scripts/packaging/film.sh mirror 340 <out>
```

The edit is kept outside the repo, with the master (1920x1080 at 60 fps) and its sources: a page drawn frame by frame by headless Chrome (`film.html`, `film.js`, `cut.json` for which second of which take each scene shows, `timeline.json` for captions and beats), the score (`music.py`, numpy and scipy), and `build.sh render encode`, which makes these two files. `film.sh` needs `IWR_MEDIA_SRC`, the folder with the downloaded models (it links only the ones a take needs into a folder of its own).
