// The phone view, recorded for the film (scripts/packaging/film.sh phone): node film-phone.mjs URL OUTDIR
// Opens the 127.0.0.1 phone link in isolated headless Chromium (as scripts/e2e/phone-shot.sh:
// empty environment, scratch profile, only 127.0.0.1 resolvable, Noto Sans CJK only), at a
// phone's 390x844 CSS px and DPR 3, and saves every screencast frame as OUTDIR/<epoch-ms>.png.
// Writes OUTDIR/ready once the page has its first frame; stops when OUTDIR/stop appears.
import { spawn } from 'node:child_process';
import fs from 'node:fs'; import path from 'node:path'; import os from 'node:os';
const [url, out] = process.argv.slice(2);
if (!/^http:\/\/127\.0\.0\.1:\d+\//.test(url)) { console.error('only http://127.0.0.1 links'); process.exit(2); }
fs.mkdirSync(out, { recursive: true });
const font = process.env.IWR_FONT_REGULAR; const chromium = process.env.FILM_CHROMIUM;
if (!font || !chromium) { console.error('needs IWR_FONT_REGULAR and FILM_CHROMIUM'); process.exit(2); }
const scratch = fs.mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), 'iwr-film-phone-'));
for (const d of ['home', 'rt', 'fc', 'profile']) fs.mkdirSync(path.join(scratch, d), { mode: 0o700 });
fs.writeFileSync(path.join(scratch, 'fonts.conf'), `<?xml version="1.0"?>\n<!DOCTYPE fontconfig SYSTEM "fonts.dtd">\n<fontconfig><dir>${path.dirname(font)}</dir><cachedir>${scratch}/fc</cachedir></fontconfig>\n`);
const env = { PATH: process.env.PATH, HOME: `${scratch}/home`, XDG_RUNTIME_DIR: `${scratch}/rt`, XDG_CONFIG_HOME: `${scratch}/home/.config`, XDG_CACHE_HOME: `${scratch}/home/.cache`,
  FONTCONFIG_FILE: `${scratch}/fonts.conf`, DBUS_SESSION_BUS_ADDRESS: 'disabled:', DBUS_SYSTEM_BUS_ADDRESS: 'unix:path=/nonexistent/system_bus_socket', TZ: 'UTC', LANG: 'C.UTF-8' };
const p = spawn(chromium, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${scratch}/profile`, '--no-first-run', '--no-default-browser-check',
  '--disable-background-networking', '--disable-component-update', '--disable-sync', '--disable-default-apps', '--disable-extensions', '--no-pings',
  '--password-store=basic', '--use-mock-keychain', '--hide-scrollbars', '--mute-audio', '--font-render-hinting=none', '--force-color-profile=srgb',
  '--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1', 'about:blank'], { env, stdio: ['ignore', 'ignore', 'pipe'] });
const wait = ms => new Promise(r => setTimeout(r, ms));
const portFile = path.join(scratch, 'profile', 'DevToolsActivePort');
for (let i = 0; i < 600 && !fs.existsSync(portFile); i++) await wait(100);
await wait(300);
const pn = fs.readFileSync(portFile, 'utf8').split('\n')[0];
let tab; for (let i = 0; i < 50 && !tab; i++) { try { tab = (await (await fetch(`http://127.0.0.1:${pn}/json`)).json()).find(t => t.type === 'page'); } catch { await wait(200); } }
const ws = new WebSocket(tab.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
let id = 0; const cb = new Map(); let frames = 0;
const send = (method, params = {}) => new Promise((r, j) => { cb.set(++id, [r, j]); ws.send(JSON.stringify({ id, method, params })); });
ws.onmessage = m => {
  const d = JSON.parse(m.data);
  if (d.id) { const c = cb.get(d.id); cb.delete(d.id); d.error ? c[1](new Error(JSON.stringify(d.error))) : c[0](d.result); return; }
  if (d.method === 'Page.screencastFrame') {
    const t = Math.round(d.params.metadata.timestamp * 1000);
    fs.writeFileSync(path.join(out, `${t}.png`), Buffer.from(d.params.data, 'base64')); frames++;
    send('Page.screencastFrameAck', { sessionId: d.params.sessionId });
    if (frames === 1) fs.writeFileSync(path.join(out, 'ready'), '');
  }
};
await send('Page.enable');
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 3, mobile: true });
await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] });
await send('Page.navigate', { url });
await wait(1500);
await send('Page.startScreencast', { format: 'png', maxWidth: 1170, maxHeight: 2532, everyNthFrame: 1 });
while (!fs.existsSync(path.join(out, 'stop'))) await wait(200);
await send('Page.stopScreencast').catch(() => {});
ws.close(); p.kill(); await wait(500); fs.rmSync(scratch, { recursive: true, force: true, maxRetries: 5 });
console.error(`frames ${frames}`); process.exit(0);
