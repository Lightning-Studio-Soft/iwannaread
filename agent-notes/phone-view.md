# Phone view
Read before working on iwr-remote (the phone view's server and page) or the phone view in the app.

## Testing web pages in headless Chromium

Report: `docs/phase2/phone-view.md`. Run: `nix develop -c scripts/e2e/phone-view.sh` (→ `docs/verification/phase2/phone-view`).
- **Web pages are tested in headless Chromium over the DevTools protocol** (`crates/remote/examples/browser_e2e.rs`): `Emulation.setEmulatedMedia` sets `prefers-color-scheme`, `Page.addScriptToEvaluateOnNewDocument` installs probes (CSP-violation log) or removes APIs, `Accessibility.getFullAXTree` gives accessible names, `Page.captureScreenshot` the evidence. Poll with `Runtime.evaluate` and treat exceptions as "not yet": right after `Page.navigate` the document may not exist.
- Run Chromium only through `scripts/e2e/phone-view.sh`: empty environment, scratch profile, `DBUS_SESSION_BUS_ADDRESS=disabled:`, every host name mapped to NOTFOUND, servers on 127.0.0.1. With only Noto Sans CJK in its fontconfig the screenshots are byte-identical between runs.
- Headless Chromium can outlive its driver (`ppid=2`) and keep deleted profile files open. Find it with `pgrep -f iwr-phone-view` and kill it by PID.

## Secure contexts and Trusted Types

- **`http://127.0.0.1` is a secure context, a LAN address is not.** APIs limited to secure contexts (Screen Wake Lock, clipboard, service workers) work in local tests and are missing on a phone loading `http://192.168.x.x`. Simulate that with an init script that deletes the API.
- Under `require-trusted-types-for 'script'` any `innerHTML` assignment throws; build the page's DOM with `textContent` only.

## In the app

- `crates/app/src/phone.rs`: the overlay owns the server and publishes every command it handles (`Overlay::control`). So `ctl line …` and `ctl json '{"cmd":"blocks",…}'` reach the phones too, with no pipeline. `ctl setting phone on|off` toggles it, and `ctl status` gives `phone_url` (with the token) and `phone_viewers`.
- **Tests set `IWR_PHONE_BIND=127.0.0.1:0`** (an `IP:PORT`), so the app's server never listens on the LAN. `scripts/e2e/phone-shot.sh URL OUT` opens a 127.0.0.1 link in isolated headless Chromium and saves `OUT.html` (the DOM after the WebSocket snapshot) and `OUT.png`. `area.sh` section 11 uses both.
- Logs carry the address only, never the token.
- In the Fedora VM, 127.0.0.1:47616 reaches the phone view's 47615 through firewalld (agent-notes/machines.md "Fedora 44 KDE VM").
