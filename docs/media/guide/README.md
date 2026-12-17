# Pictures for the console guide

Real runs of the release `iwannaread` on headless sway at 1280x800, taken 2026-12-17 by
`scripts/packaging/media-console.sh`. The capture card is a fake one: the app reads a folder of
frames (`--capture card:frames:DIR`) made from the visual-novel scene of `iwr-hdmi-sim`, the
project's own test pictures with encoder noise added. The card list shows one fake node, `iwr HDMI
sim`, in a private mount namespace, so the host's own video devices are never listed or opened.
No commercial game and no console maker's logo is in either picture.

| File | Shows | Engine |
|---|---|---|
| `console-setup.png` | The first-run setup's "What are you playing on?" step, cropped to the sheet: **A console** chosen and the simulated capture card listed, with **Look again** | none chosen yet |
| `console-mirror.png` | The translated mirror of the fake console's picture; the mirror's close mark on the right | Local AI, run by iwannaread: Gemma 4 12B (`gemma-4-12b-it-qat-q4_0.gguf`), on the GPU; its speed check said 1.1 s a line. The speaker's name is translated by the model too ("Aoi"), the line as "Buying more manga? There's no room left on the shelf." |

```sh
cargo build --release -p iwannaread -p iwr-hdmi-sim && cargo build -p iwr-wl-input
export IWR_LLAMA_SERVER=$(nix develop .#llm -c sh -c 'command -v llama-server')
nix develop -c bash scripts/packaging/media-console.sh 344 out   # IWR_MEDIA_ENGINE=built-in for the offline translator
oxipng -o 4 --strip safe docs/media/guide/*.png
```
