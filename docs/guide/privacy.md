# Privacy: what leaves your computer

Text recognition always runs on your computer. Screenshots and pictures of your screen
never leave it, with any engine. iwannaread has no account, no analytics and no telemetry.

## By engine

### Built in

Nothing leaves your computer while translating.

### Local AI

The text goes to the model server iwannaread starts on your own PC (127.0.0.1); nothing
leaves your computer. With the "Ollama" or "A server I run" choice, the same text goes to
the address you set (your own computer, unless you point it elsewhere).

### Online AI (Anthropic or OpenRouter)

The request goes to `api.anthropic.com` or `openrouter.ai` with your key. It contains
**text only**:

- the line read from the screen, and the speaker's name when the game shows one;
- the recent lines and their translations, for context;
- the glossary terms that appear in them;
- a short summary of the scene so far, which the same model writes from earlier lines;
- for a short label in a picked area (a button, a menu item), the other text read on the
  same screen, so the label is translated in context;
- a short warm-up request when the engine starts, so the first line is answered sooner.

What the provider does with it is governed by its own terms and your account. OpenRouter
passes the text on to the model's provider.

### DeepL (command line only)

The lines go to DeepL's API with your key.

## Downloads

The first start, `iwannaread download-models` and Local AI's models come from
`huggingface.co`, which sees your IP address and the files requested. If you sign in to
Hugging Face in Settings, your account is known to it, and the token stays in your
keyring. Nothing else is sent.

## Phone view (off by default)

When you turn it on, iwannaread serves a page on your local network (port 47615). It sends
the original text and the translations to devices that open the page's link; no pictures.
The link carries a random 128-bit token, new on each start, and every request without it is
refused. The traffic is not encrypted, so anyone who can watch your Wi-Fi could read it.

## Capture cards

A console's picture is read from the card on your PC and never leaves it. iwannaread lists
capture devices without opening them, and opens only the one you pick, so it never switches
on a webcam by itself.

## What is kept on your computer

| What | Where |
|---|---|
| Settings | `~/.config/iwannaread/config.toml`, saved on every change |
| Your glossaries | `~/.config/iwannaread/glossaries/` |
| Your themes | `~/.config/iwannaread/themes/` |
| Translation memory of past lines (so a repeated line is shown at once) | `~/.local/share/iwannaread/tm.sqlite3` |
| Downloaded models | `~/.local/share/iwannaread/models` |
| API keys and the Hugging Face token | Your desktop's keyring, under the service name `iwannaread` |

On Windows the first three are in `%APPDATA%\iwannaread`, the next two in `%LOCALAPPDATA%\iwannaread`,
and the keys are in Credential Manager.

The Flatpak keeps its files under `~/.var/app/com.lightningstudiosoft.iwannaread/`
instead. Delete `config.toml` and the setup runs again on the next start.

Found a security problem? [SECURITY.md](../../SECURITY.md).
