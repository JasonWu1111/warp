#!/usr/bin/env node
// Exercises chrome-mirror.mjs against an isolated headless Chrome with a throwaway profile.
//
//   node script/chrome-mirror/selftest.mjs

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'chrome-mirror-selftest-'));
const port = 9334;
const maxFps = 15;
const base = `http://127.0.0.1:${port}`;
const chromeBin = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const page =
  'data:text/html,<body style="font:80px sans-serif;background:%23234"><h1 id=t style="color:white">0</h1>' +
  '<script>let n=0;(function f(){t.textContent="frame "+(++n);requestAnimationFrame(f)})()</script>';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const children = [];
const failures = [];
const check = (label, ok, detail) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${detail ? ` (${detail})` : ''}`);
  if (!ok) failures.push(label);
};

async function waitFor(label, fn, timeoutMs = 20000) {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const value = await fn().catch(() => null);
    if (value) return value;
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${label}`);
    await sleep(200);
  }
}

try {
  children.push(
    spawn(
      chromeBin,
      [
        '--headless=new',
        '--remote-debugging-port=0',
        `--user-data-dir=${profile}`,
        '--no-first-run',
        '--no-default-browser-check',
        '--window-size=1200,800',
        page,
      ],
      { stdio: 'ignore' },
    ),
  );
  await waitFor('DevToolsActivePort', async () =>
    fs.existsSync(path.join(profile, 'DevToolsActivePort')),
  );

  children.push(
    spawn(
      process.execPath,
      [
        path.join(here, 'chrome-mirror.mjs'),
        '--port',
        String(port),
        '--max-fps',
        String(maxFps),
        '--user-data-dir',
        profile,
      ],
      { stdio: 'ignore' },
    ),
  );

  const status = () => fetch(`${base}/status`).then((r) => r.json());
  const connected = await waitFor('connect', async () => {
    const s = await status();
    return s.phase === 'connected' && s.targets.length > 0 ? s : null;
  });
  check('connects and lists the page', true);
  check('does not mirror a tab no agent is driving', connected.target === null);

  await fetch(`${base}/select?target=${connected.targets[0].id}`);

  let seq = 0;
  let frames = 0;
  let lastFrame = null;
  const started = Date.now();
  while (Date.now() - started < 4000) {
    const res = await fetch(`${base}/frame?after=${seq}`);
    if (res.status !== 200) continue;
    seq = Number(res.headers.get('X-Seq'));
    lastFrame = Buffer.from(await res.arrayBuffer());
    frames++;
  }
  const isJpeg = lastFrame?.[0] === 0xff && lastFrame?.[1] === 0xd8;
  check('serves JPEG frames', frames > 0 && isJpeg, `${frames} frames in 4s`);

  const { stats, error } = await status();
  check('frames come from the screencast', stats.lastSource === 'screencast');
  check('frame rate stays under the cap', stats.fps <= maxFps + 1, `${stats.fps} fps`);
  check('reports no error', error === null, String(error));

  // With no frame requests the service must stop capturing, even though the page keeps animating.
  await waitFor('capture to pause', async () => !(await status()).capturing, 12000);
  const paused = (await status()).stats.screencastFrames;
  await sleep(1500);
  const stillPaused = (await status()).stats.screencastFrames;
  check('stops capturing once no viewer asks for frames', stillPaused === paused, `${stillPaused - paused} frames while idle`);

  await fetch(`${base}/frame?after=${seq}`).then((res) => res.arrayBuffer());
  await waitFor(
    'capture to resume',
    async () => {
      const s = await status();
      return s.capturing && s.stats.screencastFrames > stillPaused;
    },
    5000,
  );
  check('resumes capturing when a viewer returns', true);

  const forged = await fetch(`${base}/status`, { headers: { Origin: 'https://example.com' } });
  check('rejects cross-origin requests', forged.status === 403, `HTTP ${forged.status}`);
} catch (err) {
  check(err.message, false);
} finally {
  for (const child of children) child.kill('SIGKILL');
  fs.rmSync(profile, { recursive: true, force: true });
}

process.exitCode = failures.length ? 1 : 0;
