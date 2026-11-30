#!/usr/bin/env node
// Mirrors the Chrome tab an agent is driving into a local web page, read-only, over the
// Chrome DevTools Protocol. Zero dependencies; runs on Node 18+.
//
//   node chrome-mirror.mjs [--port 9333] [--max-fps 15] [--user-data-dir <chrome profile root>]

import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { EventEmitter } from 'node:events';

const args = parseArgs(process.argv.slice(2));
const HTTP_PORT = Number(args.port ?? 9333);
const USER_DATA_DIR =
  args['user-data-dir'] ?? path.join(os.homedir(), 'Library/Application Support/Google/Chrome');
const ACTIVE_PORT_FILE = path.join(USER_DATA_DIR, 'DevToolsActivePort');

const MIN_FRAME_INTERVAL_MS = 1000 / Number(args['max-fps'] ?? 15);
const SCREENCAST_SILENCE_MS = 1500;
const POLL_INTERVAL_MS = 700;
const MAX_POLL_INTERVAL_MS = 4000;
const VIEWER_IDLE_MS = 5000;
const LONG_POLL_TIMEOUT_MS = 15000;

function parseArgs(argv) {
  const out = {};
  for (let i = 0; i < argv.length; i++) {
    if (argv[i].startsWith('--')) out[argv[i].slice(2)] = argv[++i];
  }
  return out;
}

class WsClient extends EventEmitter {
  constructor(host, port, wsPath) {
    super();
    this.buf = Buffer.alloc(0);
    this.parts = [];
    // No Origin header: Chrome rejects DevTools WebSocket handshakes that carry an origin it has
    // not been told to allow.
    const req = http.request({
      host,
      port,
      path: wsPath,
      headers: {
        Connection: 'Upgrade',
        Upgrade: 'websocket',
        'Sec-WebSocket-Key': crypto.randomBytes(16).toString('base64'),
        'Sec-WebSocket-Version': '13',
      },
    });
    req.on('upgrade', (_res, socket, head) => {
      this.socket = socket;
      socket.setNoDelay(true);
      socket.on('data', (chunk) => this.onData(chunk));
      socket.on('close', () => this.emit('close'));
      socket.on('error', (err) => this.emit('error', err));
      this.emit('open');
      if (head?.length) this.onData(head);
    });
    req.on('response', (res) => {
      res.resume();
      this.emit('error', new Error(`handshake rejected (HTTP ${res.statusCode})`));
    });
    req.on('error', (err) => this.emit('error', err));
    req.end();
  }

  onData(chunk) {
    this.buf = this.buf.length ? Buffer.concat([this.buf, chunk]) : chunk;
    for (;;) {
      const b = this.buf;
      if (b.length < 2) return;
      const fin = (b[0] & 0x80) !== 0;
      const opcode = b[0] & 0x0f;
      const masked = (b[1] & 0x80) !== 0;
      let len = b[1] & 0x7f;
      let offset = 2;
      if (len === 126) {
        if (b.length < 4) return;
        len = b.readUInt16BE(2);
        offset = 4;
      } else if (len === 127) {
        if (b.length < 10) return;
        len = Number(b.readBigUInt64BE(2));
        offset = 10;
      }
      if (masked) offset += 4;
      if (b.length < offset + len) return;
      let payload = b.subarray(offset, offset + len);
      if (masked) {
        const mask = b.subarray(offset - 4, offset);
        payload = Buffer.from(payload);
        for (let i = 0; i < payload.length; i++) payload[i] ^= mask[i & 3];
      }
      this.buf = b.subarray(offset + len);

      if (opcode === 0x8) {
        this.socket.end();
        return;
      }
      if (opcode === 0x9) {
        this.sendFrame(0xa, payload);
        continue;
      }
      if (opcode === 0xa) continue;
      if (opcode === 0x0) this.parts.push(payload);
      else this.parts = [payload];
      if (fin) {
        const message = Buffer.concat(this.parts).toString('utf8');
        this.parts = [];
        this.emit('message', message);
      }
    }
  }

  send(text) {
    this.sendFrame(0x1, Buffer.from(text));
  }

  sendFrame(opcode, payload) {
    const len = payload.length;
    let header;
    if (len < 126) {
      header = Buffer.alloc(2);
      header[1] = 0x80 | len;
    } else if (len < 65536) {
      header = Buffer.alloc(4);
      header[1] = 0x80 | 126;
      header.writeUInt16BE(len, 2);
    } else {
      header = Buffer.alloc(10);
      header[1] = 0x80 | 127;
      header.writeBigUInt64BE(BigInt(len), 2);
    }
    header[0] = 0x80 | opcode;
    const mask = crypto.randomBytes(4);
    const body = Buffer.allocUnsafe(len);
    for (let i = 0; i < len; i++) body[i] = payload[i] ^ mask[i & 3];
    this.socket.write(Buffer.concat([header, mask, body]));
  }

  close() {
    this.socket?.destroy();
  }
}

class Cdp extends EventEmitter {
  constructor(ws) {
    super();
    this.ws = ws;
    this.nextId = 0;
    this.pending = new Map();
    ws.on('message', (raw) => {
      const msg = JSON.parse(raw);
      if (msg.id === undefined) {
        this.emit(msg.method, msg.params, msg.sessionId);
        return;
      }
      const waiter = this.pending.get(msg.id);
      if (!waiter) return;
      this.pending.delete(msg.id);
      if (msg.error) waiter.reject(new Error(msg.error.message));
      else waiter.resolve(msg.result);
    });
  }

  send(method, params = {}, sessionId) {
    const id = ++this.nextId;
    const message = { id, method, params };
    if (sessionId) message.sessionId = sessionId;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify(message));
    });
  }

  abort(reason) {
    for (const waiter of this.pending.values()) waiter.reject(new Error(reason));
    this.pending.clear();
  }
}

const state = { phase: 'waiting-for-chrome', error: null, lastTriedEndpoint: null };
const targets = new Map();
const stats = { screencastFrames: 0, pollFrames: 0, pollOnlyChanges: 0, recent: [] };
let cdp = null;
let ws = null;
let current = null;
let pendingTargetId = null;
let selectChain = Promise.resolve();
let latest = { seq: 0, buf: null, at: 0, source: null };
let waiters = [];
let pollBusy = false;
let nextAckAt = 0;
let lastFrameRequestAt = 0;

function readEndpointFile() {
  try {
    return fs.readFileSync(ACTIVE_PORT_FILE, 'utf8').trim();
  } catch {
    return null;
  }
}

// Every connection attempt makes Chrome show a consent dialog, so this is only called once per
// distinct endpoint or on an explicit request from the viewer.
function connect() {
  if (state.phase === 'connecting' || state.phase === 'connected') return;
  const endpoint = readEndpointFile();
  if (!endpoint) {
    state.phase = 'waiting-for-chrome';
    return;
  }
  const [port, wsPath] = endpoint.split('\n');
  state.phase = 'connecting';
  state.error = null;
  state.lastTriedEndpoint = endpoint;

  const socket = new WsClient('127.0.0.1', Number(port), wsPath);
  ws = socket;
  socket.on('open', () => onOpen(socket).catch((err) => disconnect(socket, err.message)));
  socket.on('error', (err) => disconnect(socket, err.message));
  socket.on('close', () => disconnect(socket, 'connection closed by Chrome'));
}

function disconnect(socket, reason) {
  if (socket !== ws) return;
  ws = null;
  socket.close();
  cdp?.abort(reason);
  cdp = null;
  current = null;
  pendingTargetId = null;
  targets.clear();
  state.phase = 'disconnected';
  state.error = reason;
  console.log(`[mirror] disconnected: ${reason}`);
}

async function onOpen(socket) {
  cdp = new Cdp(socket);
  cdp.on('Target.targetCreated', ({ targetInfo }) => upsertTarget(targetInfo));
  cdp.on('Target.targetInfoChanged', ({ targetInfo }) => upsertTarget(targetInfo));
  cdp.on('Target.targetDestroyed', ({ targetId }) => {
    targets.delete(targetId);
    if (current?.targetId === targetId) current = null;
  });
  cdp.on('Target.detachedFromTarget', ({ sessionId }) => {
    if (current?.sessionId === sessionId) current = null;
  });
  cdp.on('Page.screencastFrame', onScreencastFrame);
  state.phase = 'connected';
  console.log('[mirror] connected to Chrome');
  await cdp.send('Target.setDiscoverTargets', { discover: true });
}

function upsertTarget(info) {
  const mirrorable = info.type === 'page' && !/^(devtools|chrome-extension):/.test(info.url);
  if (!mirrorable) {
    targets.delete(info.targetId);
    return;
  }
  const previous = targets.get(info.targetId);
  const attachedByUs = current?.targetId === info.targetId || pendingTargetId === info.targetId;
  // `attached` cannot tell our own session from someone else's, so while we hold a session on a
  // target its last known external state is kept.
  const externallyAttached = attachedByUs ? (previous?.externallyAttached ?? false) : info.attached;
  targets.set(info.targetId, {
    id: info.targetId,
    title: info.title,
    url: info.url,
    externallyAttached,
  });
  // Another debugger attaching to a tab is the signal that an agent started driving it.
  const becameDriven = externallyAttached && !previous?.externallyAttached;
  if (becameDriven && !current?.manual) select(info.targetId, false);
}

function select(targetId, manual) {
  selectChain = selectChain.then(() => doSelect(targetId, manual)).catch(() => {});
  return selectChain;
}

async function doSelect(targetId, manual) {
  if (!cdp) return;
  if (current?.targetId === targetId) {
    current.manual = manual;
    return;
  }
  const previous = current;
  current = null;
  pendingTargetId = targetId;
  try {
    if (previous) {
      await cdp.send('Target.detachFromTarget', { sessionId: previous.sessionId }).catch(() => {});
    }
    const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
    current = {
      targetId,
      sessionId,
      manual,
      capturing: false,
      lastScreencastAt: 0,
      lastPollHash: null,
      lastPollAt: 0,
      pollIntervalMs: POLL_INTERVAL_MS,
      screencastSincePoll: 0,
    };
    console.log(`[mirror] mirroring ${targets.get(targetId)?.url ?? targetId}`);
    syncCapture();
  } catch (err) {
    state.error = `attach failed: ${err.message}`;
    current = null;
  } finally {
    pendingTargetId = null;
  }
}

function hasViewer() {
  return waiters.length > 0 || Date.now() - lastFrameRequestAt < VIEWER_IDLE_MS;
}

// Capturing costs Chrome an encode per frame, so it only runs while a viewer is asking for frames.
function syncCapture() {
  const session = current;
  if (!cdp || !session) return;
  const wanted = hasViewer();
  if (wanted === session.capturing) return;
  session.capturing = wanted;
  if (wanted) {
    session.lastScreencastAt = Date.now();
    cdp
      .send(
        'Page.startScreencast',
        { format: 'jpeg', quality: 70, maxWidth: 1600, maxHeight: 1200 },
        session.sessionId,
      )
      .catch((err) => {
        state.error = `screencast failed: ${err.message}`;
        session.capturing = false;
      });
  } else {
    cdp.send('Page.stopScreencast', {}, session.sessionId).catch(() => {});
  }
}

function onScreencastFrame(params, sessionId) {
  // Chrome stops sending frames while earlier ones are unacknowledged, so spacing the acks caps
  // the frame rate. Uncapped, an animating page streams at the display refresh rate.
  const now = Date.now();
  nextAckAt = Math.max(now, nextAckAt + MIN_FRAME_INTERVAL_MS);
  const ack = () =>
    cdp?.send('Page.screencastFrameAck', { sessionId: params.sessionId }, sessionId).catch(() => {});
  setTimeout(ack, nextAckAt - now);
  if (current?.sessionId !== sessionId) return;
  current.lastScreencastAt = Date.now();
  current.screencastSincePoll++;
  current.pollIntervalMs = POLL_INTERVAL_MS;
  stats.screencastFrames++;
  publish(Buffer.from(params.data, 'base64'), 'screencast');
}

// Screencast only emits while Chrome is compositing the tab. Screenshots still work for hidden or
// occluded tabs, so they cover the gaps; a changed screenshot with no screencast frame in between
// means the screencast missed an update.
async function pollScreenshot() {
  const session = current;
  if (!cdp || !session || !session.capturing || pollBusy) return;
  const now = Date.now();
  if (now - session.lastScreencastAt < SCREENCAST_SILENCE_MS) return;
  if (now - session.lastPollAt < session.pollIntervalMs) return;
  session.lastPollAt = now;
  pollBusy = true;
  try {
    const { data } = await cdp.send(
      'Page.captureScreenshot',
      { format: 'jpeg', quality: 60, optimizeForSpeed: true },
      session.sessionId,
    );
    if (current !== session) return;
    const buf = Buffer.from(data, 'base64');
    const hash = crypto.createHash('sha1').update(buf).digest('hex');
    if (hash !== session.lastPollHash) {
      if (session.lastPollHash && session.screencastSincePoll === 0) stats.pollOnlyChanges++;
      session.lastPollHash = hash;
      session.pollIntervalMs = POLL_INTERVAL_MS;
      stats.pollFrames++;
      publish(buf, 'screenshot');
    } else {
      // A static page needs no fast polling; the rate recovers as soon as something changes.
      session.pollIntervalMs = Math.min(session.pollIntervalMs * 2, MAX_POLL_INTERVAL_MS);
    }
    session.screencastSincePoll = 0;
  } catch (err) {
    state.error = `screenshot failed: ${err.message}`;
  } finally {
    pollBusy = false;
  }
}

function publish(buf, source) {
  const now = Date.now();
  latest = { seq: latest.seq + 1, buf, at: now, source };
  stats.recent.push(now);
  while (stats.recent.length && now - stats.recent[0] > 5000) stats.recent.shift();
  for (const wake of waiters.splice(0)) wake();
}

function statusJson() {
  const now = Date.now();
  const selected = current && targets.get(current.targetId);
  return {
    phase: state.phase,
    error: state.error,
    remoteDebuggingEnabled: readEndpointFile() !== null,
    target: selected ? { ...selected, manual: current.manual } : null,
    capturing: current?.capturing ?? false,
    targets: [...targets.values()],
    stats: {
      screencastFrames: stats.screencastFrames,
      pollFrames: stats.pollFrames,
      pollOnlyChanges: stats.pollOnlyChanges,
      fps: stats.recent.filter((at) => now - at <= 5000).length / 5,
      lastFrameAgeMs: latest.at ? now - latest.at : null,
      lastSource: latest.source,
    },
  };
}

// Blocks pages on other origins, and DNS-rebound hostnames, from reading frames or switching tabs.
function isTrustedRequest(req) {
  const host = req.headers.host;
  if (host !== `127.0.0.1:${HTTP_PORT}` && host !== `localhost:${HTTP_PORT}`) return false;
  const origin = req.headers.origin;
  return origin === undefined || origin === `http://${host}`;
}

function serveFrame(url, req, res) {
  lastFrameRequestAt = Date.now();
  syncCapture();
  const after = Number(url.searchParams.get('after') ?? 0);
  const trySend = () => {
    if (!latest.buf || latest.seq <= after) return false;
    res.writeHead(200, {
      'Content-Type': 'image/jpeg',
      'Cache-Control': 'no-store',
      'X-Seq': String(latest.seq),
    });
    res.end(latest.buf);
    return true;
  };
  if (trySend()) return;
  const finish = () => {
    clearTimeout(timer);
    waiters = waiters.filter((w) => w !== finish);
    if (!res.writableEnded && !trySend()) res.writeHead(204).end();
  };
  const timer = setTimeout(finish, LONG_POLL_TIMEOUT_MS);
  waiters.push(finish);
  req.on('close', () => {
    clearTimeout(timer);
    waiters = waiters.filter((w) => w !== finish);
  });
}

const server = http.createServer((req, res) => {
  if (!isTrustedRequest(req)) {
    res.writeHead(403).end();
    return;
  }
  const url = new URL(req.url, `http://${req.headers.host}`);
  const json = (body) => {
    res.writeHead(200, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' });
    res.end(JSON.stringify(body));
  };
  switch (url.pathname) {
    case '/':
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' });
      res.end(VIEWER_HTML);
      return;
    case '/status':
      json(statusJson());
      return;
    case '/frame':
      serveFrame(url, req, res);
      return;
    case '/select': {
      const targetId = url.searchParams.get('target');
      if (targetId && targets.has(targetId)) {
        select(targetId, true).then(() => json(statusJson()));
      } else {
        if (current) current.manual = false;
        json(statusJson());
      }
      return;
    }
    case '/connect':
      connect();
      json(statusJson());
      return;
    default:
      res.writeHead(404).end();
  }
});

const VIEWER_HTML = `<!doctype html>
<meta charset="utf-8">
<title>Chrome Mirror</title>
<style>
  html, body { margin: 0; height: 100%; background: #16181d; color: #c9ced6;
    font: 12px -apple-system, BlinkMacSystemFont, sans-serif; }
  body { display: flex; flex-direction: column; }
  #bar { display: flex; align-items: center; gap: 8px; padding: 6px 10px; background: #1f2229;
    border-bottom: 1px solid #2c3038; white-space: nowrap; }
  #dot { width: 8px; height: 8px; border-radius: 50%; background: #666; flex: none; }
  #dot.live { background: #3fb950; } #dot.wait { background: #d29922; } #dot.off { background: #f85149; }
  #title { overflow: hidden; text-overflow: ellipsis; flex: 1; }
  #stat { color: #8b929e; font-variant-numeric: tabular-nums; }
  select, button { background: #2c3038; color: inherit; border: 1px solid #3a3f49; border-radius: 4px;
    font: inherit; padding: 2px 6px; max-width: 220px; }
  #stage { flex: 1; min-height: 0; display: flex; align-items: center; justify-content: center; }
  #view { max-width: 100%; max-height: 100%; object-fit: contain; display: none; }
  #hint { max-width: 460px; line-height: 1.6; color: #8b929e; padding: 24px; }
  #hint code { color: #c9ced6; background: #2c3038; padding: 1px 4px; border-radius: 3px; }
</style>
<div id="bar">
  <span id="dot"></span>
  <span id="title">Chrome Mirror</span>
  <span id="stat"></span>
  <select id="targets"></select>
  <button id="connect" hidden>Connect</button>
</div>
<div id="stage">
  <img id="view" alt="">
  <div id="hint"></div>
</div>
<script>
  const $ = (id) => document.getElementById(id);
  const hints = {
    'waiting-for-chrome': 'Remote debugging is off. In Chrome, open <code>chrome://inspect/#remote-debugging</code> and allow remote debugging for this browser instance. The mirror connects on its own once it is on.',
    'connecting': 'Waiting for Chrome. If Chrome is showing a remote debugging prompt, choose Allow.',
    'disconnected': 'Not connected to Chrome. Press Connect to try again.',
    'idle': 'Connected. Mirroring starts when an agent begins driving a tab, or pick a tab from the menu.',
  };
  let seq = 0;
  let shownUrl = null;
  let optionsKey = '';
  let frameRequest = null;

  document.addEventListener('visibilitychange', () => {
    if (document.hidden && frameRequest) frameRequest.abort();
  });

  function whenVisible() {
    if (!document.hidden) return Promise.resolve();
    return new Promise((resolve) => {
      document.addEventListener('visibilitychange', function onChange() {
        if (document.hidden) return;
        document.removeEventListener('visibilitychange', onChange);
        resolve();
      });
    });
  }

  async function frameLoop() {
    for (;;) {
      await whenVisible();
      try {
        frameRequest = new AbortController();
        const res = await fetch('/frame?after=' + seq, { signal: frameRequest.signal });
        if (res.status === 200) {
          seq = Number(res.headers.get('X-Seq'));
          const next = URL.createObjectURL(await res.blob());
          const previous = shownUrl;
          shownUrl = next;
          $('view').src = next;
          if (previous) URL.revokeObjectURL(previous);
        } else if (res.status !== 204) {
          await new Promise((resolve) => setTimeout(resolve, 1000));
        }
      } catch {
        if (!document.hidden) await new Promise((resolve) => setTimeout(resolve, 1000));
      }
    }
  }

  async function statusLoop() {
    for (;;) {
      await whenVisible();
      try {
        render(await (await fetch('/status')).json());
      } catch {
        render({ phase: 'disconnected', error: 'mirror server is not running', targets: [], stats: {} });
      }
      await new Promise((resolve) => setTimeout(resolve, 1000));
    }
  }

  function render(s) {
    const mirroring = s.phase === 'connected' && s.target;
    $('dot').className = mirroring ? 'live' : s.phase === 'disconnected' ? 'off' : 'wait';
    $('title').textContent = mirroring ? (s.target.title || s.target.url) : 'Chrome Mirror';
    $('title').title = mirroring ? s.target.url : '';
    $('stat').textContent = mirroring
      ? s.stats.fps.toFixed(1) + ' fps \\u00b7 ' + (s.stats.lastSource || 'no frames yet')
      : '';
    $('view').style.display = mirroring && seq > 0 ? 'block' : 'none';
    const hintKey = mirroring ? null : s.phase === 'connected' ? 'idle' : s.phase;
    $('hint').style.display = hintKey ? 'block' : 'none';
    if (hintKey) $('hint').innerHTML = hints[hintKey] + (s.error ? '<br><br>' + escapeHtml(s.error) : '');
    $('connect').hidden = s.phase !== 'disconnected';

    const key = JSON.stringify([s.targets.map((t) => [t.id, t.title]), s.target && s.target.id, s.target && s.target.manual]);
    if (key === optionsKey) return;
    optionsKey = key;
    const menu = $('targets');
    menu.hidden = s.targets.length === 0;
    menu.replaceChildren(new Option('Follow agent', ''));
    for (const t of s.targets) {
      menu.add(new Option((t.externallyAttached ? '\\u25cf ' : '') + (t.title || t.url).slice(0, 60), t.id));
    }
    menu.value = s.target && s.target.manual ? s.target.id : '';
  }

  function escapeHtml(text) {
    const span = document.createElement('span');
    span.textContent = text;
    return span.innerHTML;
  }

  $('targets').onchange = (e) => fetch('/select?target=' + encodeURIComponent(e.target.value));
  $('connect').onclick = () => fetch('/connect');
  frameLoop();
  statusLoop();
</script>
`;

setInterval(pollScreenshot, POLL_INTERVAL_MS);
setInterval(syncCapture, 1000);
setInterval(() => {
  const endpoint = readEndpointFile();
  const isNewEndpoint = endpoint !== null && endpoint !== state.lastTriedEndpoint;
  if (state.phase === 'waiting-for-chrome' || (state.phase === 'disconnected' && isNewEndpoint)) {
    connect();
  }
}, 2000);

server.listen(HTTP_PORT, '127.0.0.1', () => {
  console.log(`[mirror] viewer: http://127.0.0.1:${HTTP_PORT}/`);
  console.log(`[mirror] watching ${ACTIVE_PORT_FILE}`);
  connect();
});

process.on('SIGINT', () => process.exit(0));
process.on('SIGTERM', () => process.exit(0));
