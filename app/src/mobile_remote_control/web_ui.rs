pub const MANIFEST_JSON: &str = r####"{
  "name": "WarpX Remote",
  "short_name": "WarpX",
  "start_url": "/",
  "display": "standalone",
  "background_color": "#0d1117",
  "theme_color": "#0d1117",
  "icons": [
    {
      "src": "/icon.svg",
      "sizes": "any",
      "type": "image/svg+xml",
      "purpose": "any maskable"
    }
  ]
}"####;

pub const ICON_SVG: &str = r####"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128">
  <rect width="128" height="128" rx="28" fill="#0d1117"/>
  <rect x="10" y="10" width="108" height="108" rx="22" fill="none" stroke="#38bdf8" stroke-width="4" opacity="0.5"/>
  <path d="M36 42L58 64L36 86" fill="none" stroke="#38bdf8" stroke-width="10" stroke-linecap="round" stroke-linejoin="round"/>
  <line x1="66" y1="86" x2="94" y2="86" stroke="#e2e8f0" stroke-width="10" stroke-linecap="round"/>
</svg>"####;

pub const PAIR_EXPIRED_HTML: &str = r####"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover" />
  <meta name="theme-color" content="#0d1117" />
  <title>WarpX Remote</title>
  <style>
    body {
      margin: 0; min-height: 100dvh; display: flex; align-items: center; justify-content: center;
      background: #0d1117; color: #e6edf3; font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif;
      padding: 24px; box-sizing: border-box;
    }
    .card {
      width: 100%; max-width: 360px; background: #161b22; border: 1px solid #30363d;
      border-radius: 16px; padding: 24px; text-align: center;
    }
    h1 { font-size: 18px; margin: 0 0 8px; }
    p { font-size: 14px; color: #8b949e; line-height: 1.5; margin: 0 0 20px; }
    a {
      display: block; text-decoration: none; background: #238636; color: #fff;
      font-weight: 600; padding: 12px 16px; border-radius: 10px;
    }
  </style>
</head>
<body>
  <div class="card">
    <h1>配对链接已失效或已使用</h1>
    <p>二维码配对链接为一次性有效。请在 Mac 端 WarpX 点击刷新二维码，或使用 6 位访问码登录。</p>
    <a href="/login">输入 6 位访问码登录</a>
  </div>
</body>
</html>"####;

pub const LOGIN_HTML: &str = r####"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1,user-scalable=no,viewport-fit=cover" />
  <meta name="apple-mobile-web-app-capable" content="yes" />
  <meta name="apple-mobile-web-app-status-bar-style" content="black-translucent" />
  <meta name="theme-color" content="#0d1117" />
  <link rel="manifest" href="/manifest.webmanifest" />
  <link rel="icon" href="/icon.svg" />
  <title>WarpX Remote — 登录</title>
  <style>
    * { box-sizing: border-box; }
    body {
      margin: 0; min-height: 100dvh; display: flex; align-items: center; justify-content: center;
      background: #0d1117; color: #e6edf3; font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif;
      padding: 20px;
    }
    .card {
      width: 100%; max-width: 360px; background: #161b22; border: 1px solid #30363d;
      border-radius: 18px; padding: 28px 24px;
    }
    .logo { display: flex; align-items: center; gap: 10px; margin-bottom: 18px; }
    .logo img { width: 32px; height: 32px; }
    .logo span { font-size: 18px; font-weight: 700; letter-spacing: -0.01em; }
    p { font-size: 13px; color: #8b949e; margin: 0 0 18px; line-height: 1.5; }
    input {
      width: 100%; font-size: 28px; letter-spacing: 0.35em; text-align: center;
      padding: 14px 12px; border-radius: 12px; border: 1px solid #30363d;
      background: #0d1117; color: #f0f6fc; outline: none; font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    }
    input:focus { border-color: #38bdf8; }
    button {
      margin-top: 14px; width: 100%; padding: 13px 16px; border: 0; border-radius: 12px;
      background: #0284c7; color: #fff; font-size: 15px; font-weight: 600; cursor: pointer;
    }
    button:disabled { opacity: 0.55; }
    .err { margin-top: 12px; font-size: 13px; color: #f85149; min-height: 18px; text-align: center; }
  </style>
</head>
<body>
  <div class="card">
    <div class="logo"><img src="/icon.svg" alt="WarpX" /><span>WarpX Remote</span></div>
    <p>请输入 Mac 端 WarpX「Mobile Remote Control」面板上显示的 6 位访问码，或直接扫描二维码免密登录。</p>
    <form id="f">
      <input id="code" type="text" inputmode="numeric" pattern="[0-9 ]*" maxlength="7" autocomplete="one-time-code" placeholder="000000" autofocus />
      <button id="btn" type="submit">连接终端</button>
      <div id="err" class="err"></div>
    </form>
  </div>
  <script>
    const form = document.getElementById('f');
    const input = document.getElementById('code');
    const btn = document.getElementById('btn');
    const err = document.getElementById('err');
    async function submitCode() {
      const code = input.value.replace(/\s+/g, '');
      if (code.length < 6) { err.textContent = '请输入完整 6 位数字'; return; }
      btn.disabled = true; err.textContent = '';
      try {
        const res = await fetch('/api/login', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', 'X-WarpX-Remote': '1' },
          body: JSON.stringify({ code })
        });
        if (res.ok) { location.replace('/'); return; }
        const data = await res.json().catch(() => ({}));
        err.textContent = data.message || '访问码错误';
      } catch (e) {
        err.textContent = '网络连接失败，请稍后重试';
      } finally {
        btn.disabled = false;
      }
    }
    form.addEventListener('submit', (e) => { e.preventDefault(); submitCode(); });
    input.addEventListener('input', () => {
      if (input.value.replace(/\s+/g, '').length === 6) submitCode();
    });
  </script>
</body>
</html>"####;

pub const APP_HTML: &str = r####"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1,user-scalable=no,viewport-fit=cover" />
  <meta name="apple-mobile-web-app-capable" content="yes" />
  <meta name="apple-mobile-web-app-status-bar-style" content="black-translucent" />
  <meta name="theme-color" content="#0d1117" />
  <link rel="manifest" href="/manifest.webmanifest" />
  <link rel="icon" href="/icon.svg" />
  <title>WarpX Remote</title>
  <link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/@xterm/xterm@5.5.0/css/xterm.css" />
  <style>
    :root {
      --bg: #0d1117;
      --surface: #161b22;
      --surface-2: #1f2630;
      --border: #2d3542;
      --text: #e6edf3;
      --muted: #8b949e;
      --accent: #38bdf8;
      --danger: #f85149;
      --warn: #f59e0b;
      --ok: #22c55e;
    }
    * { box-sizing: border-box; -webkit-tap-highlight-color: transparent; }
    html, body {
      margin: 0; padding: 0; width: 100%; height: 100%;
      background: var(--bg); color: var(--text);
      font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif;
      overflow: hidden;
    }
    #app {
      position: fixed; inset: 0;
      display: flex; flex-direction: column;
      height: var(--vvh, 100dvh);
      padding-top: env(safe-area-inset-top);
      padding-bottom: env(safe-area-inset-bottom);
      background: var(--bg);
    }
    .topbar {
      display: flex; align-items: center; justify-content: space-between; gap: 8px;
      padding: 8px 12px; background: var(--surface); border-bottom: 1px solid var(--border);
      flex-shrink: 0;
    }
    .status-group { display: flex; align-items: center; gap: 8px; min-width: 0; }
    .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--muted); flex-shrink: 0; }
    .dot.live { background: var(--ok); box-shadow: 0 0 8px rgba(34,197,94,0.6); }
    .dot.warn { background: var(--warn); }
    .dot.err { background: var(--danger); }
    .status-text { font-size: 13px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .ro-badge {
      font-size: 11px; padding: 2px 6px; border-radius: 6px;
      background: rgba(245,158,11,0.18); color: #fbbf24; font-weight: 600; display: none;
    }
    .ro-badge.show { display: inline-block; }
    .top-actions { display: flex; align-items: center; gap: 6px; flex-shrink: 0; }
    .icon-btn {
      background: var(--surface-2); color: var(--text); border: 1px solid var(--border);
      border-radius: 8px; height: 30px; padding: 0 9px; font-size: 12px; font-weight: 600;
      cursor: pointer; display: inline-flex; align-items: center; justify-content: center;
    }
    .icon-btn:active { opacity: 0.7; }
    .tabs-bar {
      display: flex; align-items: center; gap: 6px; padding: 7px 10px;
      background: #11161d; border-bottom: 1px solid var(--border); flex-shrink: 0;
    }
    .tabs {
      display: flex; gap: 6px; overflow-x: auto; flex: 1; min-width: 0;
      scrollbar-width: none;
    }
    .tabs::-webkit-scrollbar { display: none; }
    .new-tab-btn {
      flex-shrink: 0; width: 30px; height: 30px; border-radius: 9px;
      border: 1px solid var(--border); background: var(--surface); color: var(--text);
      font-size: 16px; font-weight: 600; line-height: 1; cursor: pointer;
      display: inline-flex; align-items: center; justify-content: center;
    }
    .new-tab-btn:active { opacity: 0.7; }
    .new-tab-btn:disabled { opacity: 0.4; cursor: default; }
    .tab-chip {
      display: inline-flex; align-items: center; gap: 6px; flex-shrink: 0;
      padding: 6px 10px; border-radius: 9px; border: 1px solid var(--border);
      background: var(--surface); color: var(--muted); font-size: 12px; font-weight: 500;
      cursor: pointer; max-width: 210px;
    }
    .tab-chip.active { background: #17283a; border-color: var(--accent); color: #f0f6fc; }
    .tab-chip .label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .agent-dot { width: 7px; height: 7px; border-radius: 50%; flex-shrink: 0; }
    .agent-dot.in_progress { background: var(--accent); }
    .agent-dot.blocked { background: var(--warn); animation: pulse 1.2s infinite; }
    .agent-dot.success { background: var(--ok); }
    .agent-dot.failed { background: var(--danger); }
    @keyframes pulse { 0%,100% { opacity: 1; } 50% { opacity: 0.35; } }
    .agent-banner {
      display: none; align-items: center; justify-content: space-between; gap: 8px;
      padding: 7px 12px; background: rgba(245,158,11,0.14); border-bottom: 1px solid rgba(245,158,11,0.35);
      color: #fde68a; font-size: 12px; flex-shrink: 0;
    }
    .agent-banner.show { display: flex; }
    .term-wrap {
      position: relative; flex: 1; min-height: 0; overflow: auto;
      background: var(--bg); -webkit-overflow-scrolling: touch;
    }
    #terminal { width: 100%; height: 100%; padding: 6px 8px; }
    .fallback-pre {
      margin: 0; padding: 10px; color: #e6edf3; white-space: pre-wrap; word-break: break-word;
      font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px; line-height: 1.45;
    }
    .dock {
      flex-shrink: 0; background: var(--surface); border-top: 1px solid var(--border);
      padding: 6px 8px 8px; display: flex; flex-direction: column; gap: 6px;
    }
    .keybar {
      display: flex; gap: 6px; overflow-x: auto; scrollbar-width: none; padding-bottom: 2px;
    }
    .keybar::-webkit-scrollbar { display: none; }
    .kbtn {
      flex-shrink: 0; min-width: 40px; height: 34px; padding: 0 10px;
      border-radius: 8px; border: 1px solid var(--border); background: var(--surface-2);
      color: var(--text); font-size: 13px; font-weight: 600; cursor: pointer;
      font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    }
    .kbtn:active { background: #2d3948; }
    .kbtn.danger { color: #ff7b72; border-color: rgba(248,81,73,0.45); background: rgba(248,81,73,0.12); }
    .kbtn.primary { color: #7dd3fc; border-color: rgba(56,189,248,0.45); background: rgba(56,189,248,0.12); }
    .composer { display: flex; align-items: flex-end; gap: 6px; }
    .mode-pill {
      font-size: 11px; padding: 0 8px; height: 38px; border-radius: 10px;
      border: 1px solid var(--border); background: #11161d; color: var(--accent);
      display: inline-flex; align-items: center; flex-shrink: 0; font-weight: 600;
    }
    #composer-input {
      flex: 1; min-height: 38px; max-height: 110px; resize: none;
      padding: 8px 11px; border-radius: 10px; border: 1px solid var(--border);
      background: var(--bg); color: var(--text); font-size: 15px; line-height: 1.35;
      outline: none; font-family: inherit;
    }
    #composer-input:focus { border-color: var(--accent); }
    .send-btn {
      height: 38px; padding: 0 14px; border: 0; border-radius: 10px;
      background: #0284c7; color: #fff; font-size: 14px; font-weight: 600;
      cursor: pointer; flex-shrink: 0;
    }
    .send-btn:disabled { opacity: 0.45; }
    .toast {
      position: fixed; top: 56px; left: 50%; transform: translateX(-50%);
      background: rgba(22,27,34,0.95); border: 1px solid var(--border); color: var(--text);
      padding: 8px 14px; border-radius: 10px; font-size: 13px; display: none; z-index: 99;
    }
    .toast.show { display: block; }
  </style>
</head>
<body>
  <div id="app">
    <div class="topbar">
      <div class="status-group">
        <span id="conn-dot" class="dot"></span>
        <span id="conn-text" class="status-text">连接中...</span>
        <span id="ro-badge" class="ro-badge">只读</span>
      </div>
      <div class="top-actions">
        <button class="icon-btn" id="btn-font-dec" title="缩小字体">A-</button>
        <button class="icon-btn" id="btn-font-inc" title="放大字体">A+</button>
        <button class="icon-btn" id="btn-refresh" title="刷新快照">刷新</button>
        <button class="icon-btn" id="btn-logout" title="退出登录">退出</button>
      </div>
    </div>

    <div class="tabs-bar">
      <div id="tabs" class="tabs"></div>
      <button class="new-tab-btn" id="btn-new-tab" title="新建 Tab">+</button>
    </div>
    <div id="agent-banner" class="agent-banner">
      <span id="agent-banner-text"></span>
      <button class="icon-btn" id="btn-quick-enter">回车确认</button>
    </div>

    <div class="term-wrap" id="term-wrap">
      <div id="terminal"></div>
    </div>

    <div class="dock">
      <div class="keybar" id="keybar">
        <button class="kbtn danger" data-raw="\u0003">Ctrl+C</button>
        <button class="kbtn" data-raw="\u001b">Esc</button>
        <button class="kbtn" data-raw="\t">Tab</button>
        <button class="kbtn" data-raw="\u001b[Z">⇧Tab</button>
        <button class="kbtn" data-raw="\u001b[A">↑</button>
        <button class="kbtn" data-raw="\u001b[B">↓</button>
        <button class="kbtn" data-raw="\u001b[D">←</button>
        <button class="kbtn" data-raw="\u001b[C">→</button>
        <button class="kbtn primary" data-raw="\r">↵</button>
        <button class="kbtn" data-raw="y\r">y</button>
        <button class="kbtn" data-raw="n\r">n</button>
        <button class="kbtn" data-raw=" ">Space</button>
        <button class="kbtn" data-raw="\u0004">Ctrl+D</button>
        <button class="kbtn" data-raw="\u000c">Ctrl+L</button>
      </div>
      <div class="composer">
        <span id="mode-pill" class="mode-pill">Shell</span>
        <textarea id="composer-input" rows="1" placeholder="输入命令或向 Agent 发送消息..."></textarea>
        <button id="send-btn" class="send-btn">发送</button>
      </div>
    </div>
  </div>
  <div id="toast" class="toast"></div>

  <script>
    function loadScript(src) {
      return new Promise((resolve, reject) => {
        const s = document.createElement('script');
        s.src = src; s.onload = resolve; s.onerror = reject;
        document.head.appendChild(s);
      });
    }

    async function ensureXterm() {
      if (window.Terminal) return true;
      const urls = [
        'https://cdn.jsdelivr.net/npm/@xterm/xterm@5.5.0/lib/xterm.js',
        'https://unpkg.com/@xterm/xterm@5.5.0/lib/xterm.js'
      ];
      for (const u of urls) {
        try { await loadScript(u); if (window.Terminal) return true; } catch (_) {}
      }
      return false;
    }

    // Keep bottom dock pinned above iOS/Android soft keyboard.
    function syncViewportHeight() {
      const h = window.visualViewport ? window.visualViewport.height : window.innerHeight;
      document.documentElement.style.setProperty('--vvh', h + 'px');
    }
    if (window.visualViewport) {
      window.visualViewport.addEventListener('resize', syncViewportHeight);
      window.visualViewport.addEventListener('scroll', syncViewportHeight);
    }
    window.addEventListener('resize', syncViewportHeight);
    syncViewportHeight();

    const state = {
      panes: [],
      activePaneId: null,
      readOnly: false,
      fontSize: 12,
      es: null,
      term: null,
      fallbackEl: null,
      fallbackBuf: ''
    };

    const $ = (id) => document.getElementById(id);
    let toastTimer = null;
    function showToast(msg) {
      const el = $('toast');
      el.textContent = msg; el.classList.add('show');
      clearTimeout(toastTimer);
      toastTimer = setTimeout(() => el.classList.remove('show'), 2200);
    }

    function setConn(kind, text) {
      const dot = $('conn-dot');
      dot.className = 'dot ' + kind;
      $('conn-text').textContent = text;
    }

    function setReadOnly(ro) {
      state.readOnly = ro;
      $('ro-badge').classList.toggle('show', ro);
      $('send-btn').disabled = ro;
      $('btn-new-tab').disabled = ro;
    }

    function stripAnsi(s) {
      return s.replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, '').replace(/\x1b\][^\x07]*(\x07|\x1b\\)/g, '');
    }

    function resetTerminalDisplay(cols, rows) {
      if (state.term) {
        try { state.term.resize(Math.max(40, cols || 100), Math.max(16, rows || 30)); } catch (_) {}
        state.term.reset();
      } else if (state.fallbackEl) {
        state.fallbackBuf = '';
        state.fallbackEl.textContent = '';
      }
    }

    function writeTerminalData(data) {
      if (state.term) {
        state.term.write(data);
        state.term.scrollToBottom();
      } else if (state.fallbackEl) {
        const text = typeof data === 'string' ? data : new TextDecoder().decode(data);
        state.fallbackBuf = (state.fallbackBuf + stripAnsi(text)).slice(-80000);
        state.fallbackEl.textContent = state.fallbackBuf;
        const wrap = $('term-wrap');
        wrap.scrollTop = wrap.scrollHeight;
      }
    }

    function b64ToBytes(b64) {
      const bin = atob(b64);
      const out = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
      return out;
    }

    function renderTabs() {
      const container = $('tabs');
      container.innerHTML = '';
      for (const pane of state.panes) {
        const btn = document.createElement('button');
        btn.className = 'tab-chip' + (pane.pane_id === state.activePaneId ? ' active' : '');
        if (pane.cli_agent) {
          const d = document.createElement('span');
          d.className = 'agent-dot ' + pane.cli_agent.status;
          btn.appendChild(d);
        }
        const label = document.createElement('span');
        label.className = 'label';
        const prefix = pane.cli_agent ? `${pane.cli_agent.name}: ` : '';
        label.textContent = `${prefix}${pane.title}`;
        btn.appendChild(label);
        btn.onclick = () => selectPane(pane.pane_id);
        container.appendChild(btn);
      }
      updateActivePaneMeta();
    }

    function updateActivePaneMeta() {
      const pane = state.panes.find((p) => p.pane_id === state.activePaneId);
      if (!pane) return;
      const modePill = $('mode-pill');
      if (pane.cli_agent) {
        modePill.textContent = pane.cli_agent.name;
      } else {
        modePill.textContent = pane.mode === 'interactive' ? 'TUI' : 'Shell';
      }
      const banner = $('agent-banner');
      if (pane.cli_agent && pane.cli_agent.is_blocked) {
        $('agent-banner-text').textContent = `${pane.cli_agent.name}: ${pane.cli_agent.message || '等待确认'}`;
        banner.classList.add('show');
      } else {
        banner.classList.remove('show');
      }
    }

    async function fetchPanes(autoSelect) {
      try {
        const res = await fetch('/api/panes');
        if (res.status === 401) { location.replace('/login'); return; }
        if (!res.ok) return;
        const data = await res.json();
        setReadOnly(!!data.read_only);
        state.panes = data.panes || [];
        if (autoSelect || !state.panes.some((p) => p.pane_id === state.activePaneId)) {
          const preferred = state.panes.find((p) => p.is_active) || state.panes[0];
          if (preferred) selectPane(preferred.pane_id);
        }
        renderTabs();
      } catch (_) {}
    }

    function connectStream(paneId) {
      if (state.es) { state.es.close(); state.es = null; }
      setConn('warn', '连接中...');
      const es = new EventSource(`/api/panes/${encodeURIComponent(paneId)}/stream`);
      state.es = es;

      es.addEventListener('snapshot', (ev) => {
        try {
          const snap = JSON.parse(ev.data);
          resetTerminalDisplay(snap.pane.cols, snap.pane.rows);
          if (snap.ansi) writeTerminalData(snap.ansi);
          setConn('live', snap.pane.cwd || snap.pane.title || '已连接');
        } catch (_) {}
      });

      es.addEventListener('pty', (ev) => {
        try {
          const chunk = JSON.parse(ev.data);
          if (chunk.b64) writeTerminalData(b64ToBytes(chunk.b64));
        } catch (_) {}
      });

      es.addEventListener('meta', (ev) => {
        try {
          const meta = JSON.parse(ev.data);
          if (typeof meta.read_only === 'boolean') setReadOnly(meta.read_only);
        } catch (_) {}
      });

      es.addEventListener('revoked', () => {
        es.close();
        setConn('err', '会话已断开');
        location.replace('/login');
      });

      es.addEventListener('closed', () => {
        es.close();
        setConn('warn', '终端已关闭');
        fetchPanes(true);
      });

      es.onerror = () => {
        setConn('warn', '重连中...');
      };
    }

    function selectPane(paneId) {
      if (state.activePaneId === paneId && state.es) return;
      state.activePaneId = paneId;
      renderTabs();
      connectStream(paneId);
    }

    async function sendInput(payload) {
      if (!state.activePaneId) return;
      if (state.readOnly) { showToast('当前为只读模式'); return; }
      try {
        const res = await fetch(`/api/panes/${encodeURIComponent(state.activePaneId)}/input`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', 'X-WarpX-Remote': '1' },
          body: JSON.stringify(payload)
        });
        if (res.status === 401) { location.replace('/login'); return; }
        if (res.status === 403) {
          const data = await res.json().catch(() => ({}));
          showToast(data.message || '只读模式下禁止输入');
        }
      } catch (_) {
        showToast('发送失败，请检查网络');
      }
    }

    // Bind mobile quick keys.
    document.querySelectorAll('#keybar .kbtn').forEach((btn) => {
      btn.addEventListener('click', () => {
        const raw = JSON.parse('"' + btn.dataset.raw + '"');
        sendInput({ kind: 'raw', data: raw });
      });
    });

    $('btn-quick-enter').addEventListener('click', () => sendInput({ kind: 'raw', data: '\r' }));

    // Smart composer bar.
    const composer = $('composer-input');
    function submitComposer() {
      const text = composer.value;
      composer.value = '';
      composer.style.height = 'auto';
      sendInput({ kind: 'command', text });
    }
    $('send-btn').addEventListener('click', submitComposer);
    composer.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        submitComposer();
      }
    });
    composer.addEventListener('input', () => {
      composer.style.height = 'auto';
      composer.style.height = Math.min(composer.scrollHeight, 110) + 'px';
    });

    function applyFontSize(delta) {
      state.fontSize = Math.max(9, Math.min(20, state.fontSize + delta));
      if (state.term) {
        state.term.options.fontSize = state.fontSize;
      } else if (state.fallbackEl) {
        state.fallbackEl.style.fontSize = state.fontSize + 'px';
      }
    }
    $('btn-font-dec').addEventListener('click', () => applyFontSize(-1));
    $('btn-font-inc').addEventListener('click', () => applyFontSize(1));
    $('btn-refresh').addEventListener('click', () => {
      if (state.activePaneId) connectStream(state.activePaneId);
      fetchPanes(false);
    });
    $('btn-new-tab').addEventListener('click', async () => {
      if (state.readOnly) { showToast('当前为只读模式'); return; }
      const btn = $('btn-new-tab');
      btn.disabled = true;
      try {
        const res = await fetch('/api/tabs', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', 'X-WarpX-Remote': '1' },
          body: JSON.stringify({ reference_pane_id: state.activePaneId })
        });
        if (res.status === 401) { location.replace('/login'); return; }
        if (!res.ok) {
          const data = await res.json().catch(() => ({}));
          showToast(data.message || '新建 Tab 失败');
          return;
        }
        const data = await res.json();
        await fetchPanes(false);
        if (data.pane && data.pane.pane_id) {
          selectPane(data.pane.pane_id);
        }
      } catch (_) {
        showToast('新建 Tab 失败，请检查网络');
      } finally {
        btn.disabled = state.readOnly;
      }
    });
    $('btn-logout').addEventListener('click', async () => {
      await fetch('/api/logout', { method: 'POST', headers: { 'X-WarpX-Remote': '1' } }).catch(() => {});
      if (state.es) state.es.close();
      location.replace('/login');
    });

    (async () => {
      const hasXterm = await ensureXterm();
      const termContainer = $('terminal');
      if (hasXterm) {
        state.term = new window.Terminal({
          fontSize: state.fontSize,
          fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace',
          cursorBlink: true,
          scrollback: 3000,
          convertEol: false,
          theme: {
            background: '#0d1117',
            foreground: '#e6edf3',
            cursor: '#38bdf8',
            selectionBackground: 'rgba(56,189,248,0.28)'
          }
        });
        state.term.open(termContainer);
        state.term.onData((data) => sendInput({ kind: 'raw', data }));
      } else {
        const pre = document.createElement('pre');
        pre.className = 'fallback-pre';
        termContainer.appendChild(pre);
        state.fallbackEl = pre;
      }

      await fetchPanes(true);
      setInterval(() => fetchPanes(false), 4000);
    })();
  </script>
</body>
</html>"####;
