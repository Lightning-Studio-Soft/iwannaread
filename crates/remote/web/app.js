// iwannaread phone view. Plain DOM, no framework, no HTML from strings:
// every piece of text (all of it untrusted OCR and machine translation) goes
// in through textContent.
'use strict';

(() => {
  const $ = (id) => document.getElementById(id);
  const root = document.documentElement;
  const main = $('main');
  const token = new URLSearchParams(location.search).get('t') || '';
  const srcLang = root.dataset.srcLang || 'ja';
  const MAX_LINES = 200;
  // The server sends a heartbeat every data-heartbeat ms (15 s by default);
  // hearing nothing for 2.7 of them means the connection is dead.
  const WATCHDOG_MS = Math.max(3000, 2.7 * (Number(root.dataset.heartbeat) || 15000));
  const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

  // ---- per-device preferences (storage may be unavailable) ----------------

  const store = {
    get(key, fallback) {
      try {
        const v = localStorage.getItem('iwr.' + key);
        return v === null ? fallback : v;
      } catch (_) {
        return fallback;
      }
    },
    set(key, value) {
      try {
        localStorage.setItem('iwr.' + key, value);
      } catch (_) {
        /* private mode: not remembered */
      }
    },
  };

  let scale = clamp(parseFloat(store.get('scale', '1')) || 1, 0.8, 1.8);
  let showSource = store.get('source', 'on') !== 'off';
  let look = store.get('look', 'auto');

  function applyPrefs() {
    root.style.setProperty('--scale', String(scale));
    root.dataset.source = showSource ? 'on' : 'off';
    $('btn-source').setAttribute('aria-pressed', String(showSource));
    if (look === 'light' || look === 'dark') {
      root.dataset.look = look;
    } else {
      delete root.dataset.look;
    }
    const name = { light: 'light', dark: 'dark' }[look] || 'automatic';
    $('look-label').textContent = 'Colours: ' + name;
    $('btn-look').title = 'Colours: ' + name;
  }

  $('btn-source').addEventListener('click', () => {
    showSource = !showSource;
    store.set('source', showSource ? 'on' : 'off');
    applyPrefs();
  });
  $('btn-smaller').addEventListener('click', () => resize(-0.1));
  $('btn-larger').addEventListener('click', () => resize(0.1));
  function resize(step) {
    scale = clamp(Math.round((scale + step) * 10) / 10, 0.8, 1.8);
    store.set('scale', String(scale));
    const stick = following();
    applyPrefs();
    if (stick) followNewest();
  }
  $('btn-look').addEventListener('click', () => {
    look = { auto: 'light', light: 'dark', dark: 'auto' }[look] || 'auto';
    store.set('look', look);
    applyPrefs();
  });

  // ---- what is shown ------------------------------------------------------

  let state = { line: null, history: [], badge: null, paused: false, area: null };
  let seq = 0;
  let themeVersion = Number(new URL($('theme-css').href).searchParams.get('v')) || 0;

  function el(tag, cls, text, lang) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    if (lang) e.lang = lang;
    return e;
  }

  function shown(line) {
    return !!line && (line.text !== '' || line.source !== '');
  }

  function lineItem(line) {
    const li = el('li', 'line');
    if (line.speaker) li.append(el('p', 'speaker', line.speaker));
    li.append(el('p', 'tr', line.text || '…'));
    if (line.source) li.append(el('p', 'src', line.source, srcLang));
    return li;
  }

  function addToLog(line) {
    const list = $('lines');
    list.append(lineItem(line));
    while (list.children.length > MAX_LINES) list.firstElementChild.remove();
  }

  function renderLog() {
    const list = $('lines');
    list.replaceChildren(...state.history.slice(-MAX_LINES).map(lineItem));
  }

  function renderCurrent() {
    const l = state.line;
    const card = $('current');
    const badge = state.area ? null : state.badge;
    card.hidden = !l && !badge;
    card.classList.toggle('past', !!state.area);
    if (badge) card.dataset.badge = '';
    else delete card.dataset.badge;
    setBadge($('badge'), badge);
    const speaker = $('cur-speaker');
    speaker.hidden = !(l && l.speaker);
    speaker.textContent = (l && l.speaker) || '';
    const tr = $('cur-text');
    const pending = !!l && l.text === '' && !l.done;
    tr.textContent = l ? (pending ? 'Translating…' : l.text || '—') : '';
    tr.classList.toggle('pending', pending);
    if (l && !l.done && !pending) tr.dataset.streaming = '';
    else delete tr.dataset.streaming;
    const src = $('cur-source');
    src.textContent = (l && l.source) || '';
    src.lang = srcLang;
    src.hidden = !(l && l.source);
  }

  function setBadge(node, text) {
    node.hidden = !text;
    node.textContent = text || '';
  }

  // Blocks in reading order: top to bottom, then left to right on a row.
  function readingOrder(blocks) {
    const idx = blocks.map((_, i) => i);
    idx.sort((a, b) => {
      const ra = blocks[a].rect;
      const rb = blocks[b].rect;
      const ca = ra.y + ra.height / 2;
      const cb = rb.y + rb.height / 2;
      if (Math.abs(ca - cb) < Math.min(ra.height, rb.height) / 2) return ra.x - rb.x;
      return ca - cb;
    });
    return idx;
  }

  let blockText = []; // block index -> its translation element

  function renderArea() {
    const a = state.area;
    const sec = $('area');
    sec.hidden = !a;
    blockText = [];
    if (!a) return;
    setBadge($('area-badge'), state.badge);
    const fw = a.frame.width || 1;
    const fh = a.frame.height || 1;
    const map = $('map');
    map.style.aspectRatio = fw + ' / ' + fh;
    const order = readingOrder(a.blocks);
    const boxes = [];
    const items = [];
    order.forEach((i, k) => {
      const b = a.blocks[i];
      const r = b.rect;
      const box = el('div', 'map-box', String(k + 1));
      box.style.left = clamp((r.x / fw) * 100, 0, 100) + '%';
      box.style.top = clamp((r.y / fh) * 100, 0, 100) + '%';
      box.style.width = clamp((r.width / fw) * 100, 0, 100) + '%';
      box.style.height = clamp((r.height / fh) * 100, 0, 100) + '%';
      boxes.push(box);
      const li = el('li', 'block');
      li.append(el('span', 'num', String(k + 1)));
      const tr = el('p', 'tr');
      setBlockText(tr, b, a.done);
      blockText[i] = tr;
      li.append(tr);
      if (b.source) li.append(el('p', 'src', b.source, srcLang));
      items.push(li);
    });
    map.replaceChildren(...boxes);
    $('blocks').replaceChildren(...items);
    const n = a.blocks.length;
    $('area-count').textContent = '· ' + n + (n === 1 ? ' block' : ' blocks');
  }

  function setBlockText(tr, block, done) {
    const pending = block.text === '';
    tr.textContent = pending ? (done ? '—' : 'Translating…') : block.text;
    tr.classList.toggle('pending', pending);
  }

  function renderEmpty() {
    $('empty').hidden = !!(state.line || state.history.length || state.area || state.badge);
  }

  function renderAll() {
    renderLog();
    renderCurrent();
    renderArea();
    renderEmpty();
    renderStatus();
  }

  function announce(text) {
    // A polite live region: finished lines only, never every streamed piece.
    $('announcer').textContent = text;
  }

  // ---- scrolling: follow the newest line unless the reader scrolled up ----

  let lastAuto = 0; // where the page last scrolled itself to

  function nearBottom() {
    return main.scrollHeight - main.scrollTop - main.clientHeight < 80;
  }
  // The reader is where the page put them (or at the bottom), not reading
  // back through older lines.
  function following() {
    return nearBottom() || Math.abs(main.scrollTop - lastAuto) < 40;
  }
  // Show the newest text: the bottom, or in area mode the top of the block
  // list when it is taller than the screen (so its title and map show).
  function followNewest() {
    const area = $('area');
    if (state.area && !area.hidden && area.offsetHeight > main.clientHeight - 24) {
      const top = area.getBoundingClientRect().top - main.getBoundingClientRect().top;
      main.scrollTop += top - 12;
    } else {
      main.scrollTop = main.scrollHeight;
    }
    lastAuto = main.scrollTop;
    $('btn-jump').hidden = true;
  }
  main.addEventListener('scroll', () => {
    if (following()) $('btn-jump').hidden = true;
  });
  $('btn-jump').addEventListener('click', followNewest);

  // ---- applying messages (the same rules as the server's ViewState) -------

  function apply(m) {
    const l = state.line;
    switch (m.type) {
      case 'snapshot':
        state = {
          line: m.line || null,
          history: m.history || [],
          badge: m.badge || null,
          paused: !!m.paused,
          area: m.area || null,
        };
        loadTheme(m.theme);
        renderAll();
        return true;
      case 'line':
        if (l && m.generation < l.generation) return false;
        if (l && m.generation !== l.generation && shown(l)) {
          state.history.push(l);
          if (state.history.length > MAX_LINES) state.history.shift();
          addToLog(l);
        }
        state.line = { generation: m.generation, speaker: m.speaker || null, source: m.source, text: '', done: false };
        state.badge = null;
        renderCurrent();
        renderArea();
        break;
      case 'delta':
        if (!l || l.generation !== m.generation || l.done) return false;
        l.text += m.text;
        renderCurrent();
        break;
      case 'done': {
        let changed = false;
        if (l && l.generation === m.generation && !l.done) {
          l.done = true;
          renderCurrent();
          announce((l.speaker ? l.speaker + ': ' : '') + l.text);
          changed = true;
        }
        const a = state.area;
        if (a && a.generation === m.generation && !a.done) {
          a.done = true;
          renderArea();
          announce(readingOrder(a.blocks).map((i) => a.blocks[i].text).filter(Boolean).join('. '));
          changed = true;
        }
        if (!changed) return false;
        break;
      }
      case 'error':
        state.badge = m.message;
        renderCurrent();
        renderArea();
        break;
      case 'blocks':
        state.area = { generation: m.generation, frame: m.frame, blocks: m.blocks, done: false };
        renderArea();
        renderCurrent();
        break;
      case 'block_delta': {
        const a = state.area;
        if (!a || a.generation !== m.generation || a.done || !a.blocks[m.index]) return false;
        a.blocks[m.index].text += m.text;
        const tr = blockText[m.index];
        if (tr) setBlockText(tr, a.blocks[m.index], false);
        break;
      }
      case 'clear_area':
        state.area = null;
        renderArea();
        renderCurrent();
        break;
      case 'paused':
        state.paused = !!m.paused;
        renderStatus();
        break;
      case 'theme':
        loadTheme(m.version);
        return false;
      default:
        return false;
    }
    renderEmpty();
    return true;
  }

  function loadTheme(version) {
    if (!version || version === themeVersion) return;
    themeVersion = version;
    $('theme-css').href = 'theme.css?t=' + encodeURIComponent(token) + '&v=' + version;
  }

  // ---- the connection -----------------------------------------------------

  let ws = null;
  let attempt = 0;
  let retryAt = 0;
  let retryTimer = 0;
  let lastMessage = 0;
  let failures = 0;
  let expired = false;
  let stopped = false; // the PC said it stopped (close code 1001)

  function setConn(kind) {
    root.dataset.conn = kind;
    renderStatus();
  }

  function setText(node, text) {
    if (node.textContent !== text) node.textContent = text;
  }

  function renderStatus() {
    const kind = root.dataset.conn;
    let label;
    let toast = '';
    if (expired) {
      label = 'Link expired';
      toast = 'This link no longer works: iwannaread was restarted. Scan the new QR code in its settings.';
    } else if (kind === 'live') {
      label = state.paused ? 'Live · paused on the PC' : 'Live';
    } else if (kind === 'connecting' && attempt === 0) {
      label = 'Connecting…';
    } else {
      label = kind === 'connecting' ? 'Reconnecting…' : 'Offline';
      toast = (stopped ? 'iwannaread stopped sharing.' : "Can't reach the PC.") + ' The last lines stay here.';
    }
    setText($('status-text'), label);
    setText($('toast-text'), toast);
    $('toast').hidden = !toast;
    if (toast) root.dataset.toast = '';
    else delete root.dataset.toast;
    tickStatus();
  }

  // The countdown is outside the alert, so it is not read out every second.
  function tickStatus() {
    let extra = '';
    if (!expired && retryAt && root.dataset.conn === 'offline') {
      const s = Math.max(1, Math.ceil((retryAt - Date.now()) / 1000));
      extra = 'Retrying in ' + s + ' s.';
    } else if (!expired && root.dataset.conn === 'connecting' && attempt > 0) {
      extra = 'Retrying now…';
    }
    setText($('toast-extra'), extra);
  }

  function connect() {
    clearTimeout(retryTimer);
    retryAt = 0;
    if (ws) return;
    setConn('connecting');
    const scheme = location.protocol === 'https:' ? 'wss://' : 'ws://';
    let sock;
    try {
      sock = new WebSocket(scheme + location.host + '/ws?t=' + encodeURIComponent(token));
    } catch (_) {
      scheduleRetry();
      return;
    }
    ws = sock;
    sock.onopen = () => {
      attempt = 0;
      failures = 0;
      expired = false;
      stopped = false;
      lastMessage = Date.now();
      setConn('live');
    };
    sock.onmessage = (ev) => {
      lastMessage = Date.now();
      let m;
      try {
        m = JSON.parse(ev.data);
      } catch (_) {
        return;
      }
      if (!m || typeof m.type !== 'string') return;
      if (m.type === 'ping') {
        sock.send(JSON.stringify({ type: 'pong', n: m.n }));
        return;
      }
      if (typeof m.seq === 'number' && m.type !== 'snapshot') {
        if (m.seq <= seq) return; // already applied
        if (m.seq !== seq + 1) {
          // A gap: never show a wrong state; start over with a snapshot.
          drop();
          connect();
          return;
        }
      }
      if (typeof m.seq === 'number') seq = m.seq;
      const stick = following();
      if (apply(m)) {
        if (stick) followNewest();
        else $('btn-jump').hidden = false;
      }
    };
    sock.onclose = (ev) => {
      if (ws !== sock) return;
      ws = null;
      failures += 1;
      // "Stopped" lasts until a connection works again.
      stopped = stopped || ev.code === 1001;
      scheduleRetry();
      if (failures >= 3 && !expired) checkExpired();
    };
  }

  // Forget the socket without waiting for a close handshake that may never
  // come (the PC slept, the Wi-Fi changed).
  function drop() {
    const s = ws;
    ws = null;
    if (s) {
      s.onclose = null;
      s.onmessage = null;
      try {
        s.close();
      } catch (_) {
        /* already closed */
      }
    }
  }

  function scheduleRetry() {
    clearTimeout(retryTimer);
    const base = Math.min(10000, 500 * 2 ** attempt);
    attempt += 1;
    const delay = base * (0.8 + Math.random() * 0.4);
    retryAt = Date.now() + delay;
    retryTimer = setTimeout(connect, delay);
    setConn('offline');
  }

  // A page left open across a restart of the app has an old token: the
  // server answers 403, which a WebSocket cannot see but fetch can.
  function checkExpired() {
    fetch('theme.css?t=' + encodeURIComponent(token), { cache: 'no-store' })
      .then((r) => {
        if (r.status === 403) {
          expired = true;
          setConn('expired');
        }
      })
      .catch(() => {
        /* still unreachable */
      });
  }

  function wakeUp() {
    if (document.visibilityState !== 'visible') return;
    if (!ws) {
      attempt = 0;
      connect();
    }
    keepAwake();
  }

  setInterval(() => {
    if (ws && root.dataset.conn === 'live' && Date.now() - lastMessage > WATCHDOG_MS) {
      drop();
      scheduleRetry();
    }
    tickStatus();
  }, 1000);

  document.addEventListener('visibilitychange', wakeUp);
  window.addEventListener('online', wakeUp);
  window.addEventListener('pageshow', wakeUp);

  // ---- keep the screen on -------------------------------------------------

  let wakeLock = null;
  let noticeKind = '';

  function notice(kind, text) {
    if (store.get('notice.' + kind, '') === 'dismissed') return;
    noticeKind = kind;
    $('notice-text').textContent = text;
    $('notice').hidden = false;
  }
  function hideNotice(kind) {
    if (noticeKind === kind) $('notice').hidden = true;
  }
  $('btn-notice').addEventListener('click', () => {
    if (noticeKind) store.set('notice.' + noticeKind, 'dismissed');
    $('notice').hidden = true;
  });

  let requesting = false;

  async function keepAwake() {
    if (document.visibilityState !== 'visible' || wakeLock || requesting) return;
    if (!('wakeLock' in navigator)) {
      notice(
        'wake',
        window.isSecureContext
          ? "This browser can't keep the screen on. Set a longer screen timeout in your phone's settings while you play."
          : "Your phone may turn its screen off while you read: browsers only let secure (https) pages keep it on. Set a longer screen timeout in your phone's settings while you play.",
      );
      return;
    }
    requesting = true;
    try {
      const lock = await navigator.wakeLock.request('screen');
      requesting = false;
      wakeLock = lock;
      lock.addEventListener('release', () => {
        wakeLock = null;
      });
      root.dataset.wake = 'on';
      hideNotice('wake');
      hideNotice('tap');
    } catch (_) {
      requesting = false;
      // Some browsers grant it only after a tap.
      root.dataset.wake = 'denied';
      notice('tap', 'Tap anywhere to keep the screen on while you read.');
      document.addEventListener('pointerup', keepAwake, { once: true });
    }
  }

  // ---- start --------------------------------------------------------------

  applyPrefs();
  renderAll();
  connect();
  keepAwake();
})();
