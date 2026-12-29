// End to end on the dev machine: the real `atorie` server, the real `atorie-voice` child fed a WAV file,
// and the real overlay page in headless Chrome. Checks that the mouth follows the voice messages, opens in
// speech, closes in silence and goes back to neutral when voice is switched off, and that voice is not running when off.
//
// Timing comes from what the programs report, not from a fixed offset after `ready`. The overlay's mouth
// messages and the panel's meter messages are timed on the page's own clock, "page time": the sum of rendered
// frame intervals, each capped at 50 ms the way the overlay caps its own step. On a busy machine frames are
// slower, so wall time stretches, but the page's response and the windows below stay in page time.
//
// Test-only pieces, never shipped: a shell wrapper named `atorie-voice` in a temp folder, which atorie
// starts instead of the real one. It drops atorie's microphone arguments and runs the real `atorie-voice`
// with `--wav`. The WAV is 16 kHz speech from the committed CMU ARCTIC fixtures, followed by digital
// silence. No microphone is opened. Settings go to a temp HOME, and every process is stopped at the end.
// Needs a Chrome-family browser: `CHROME` from `nix develop`, or an installed Chrome on macOS.
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { chmod, copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const appDir = path.join(repo, 'app');
const clips = path.join(appDir, 'atorie-voice/tests/clips');
const chromePath = process.env.CHROME || [
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/Applications/Chromium.app/Contents/MacOS/Chromium',
].find(existsSync);

const VALID_MOODS = ['neutral', 'happy', 'hype', 'angry', 'sad', 'surprised'];
const SILENCE_MS = 2000;

// Bounds, all in page time (seconds of rendered page time, see the header).
const SPEAKING = 0.08; // the overlay's own "speaking" level: a mouth message above this is an open mouth
const SHUT = 0.02; // a mouth this small is drawn closed
const FOLLOW = 0.5; // how long the page's mouth may take to reach a new message; its ease settles in about 0.2 s
const SETTLE = 1.0; // kept sampling this long after that, so "stays closed" is seen over a span
const LOOKBACK = 0.15; // page time over which the page's mouth is compared with the messages: its ease leaves 0.05% of a change after this
const TOL = 0.02; // how far the page's mouth may lie outside the range of the messages in force over LOOKBACK
const WAIT = 30_000; // wall-clock limit on any sampling loop, so a stuck page fails instead of hanging
const STALL = 5_000; // wall-clock time with no new mouth or meter message after which a run is given up as stalled

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

function buildHostPrograms() {
  const run = spawnSync('cargo', ['build', '--locked', '-p', 'atorie', '-p', 'atorie-voice'], {
    cwd: appDir,
    encoding: 'utf8',
    timeout: 540_000,
  });
  assert.equal(run.status, 0, `cargo build failed:\n${run.stdout}\n${run.stderr}`);
  const dir = path.join(process.env.CARGO_TARGET_DIR || path.join(appDir, 'target'), 'debug');
  return { atorie: path.join(dir, 'atorie'), voice: path.join(dir, 'atorie-voice') };
}

// Pulls the 16-bit mono PCM out of a RIFF file and refuses anything else.
function pcmOf(file) {
  const buf = readFileSync(file);
  assert.equal(buf.toString('ascii', 0, 4), 'RIFF', `${file} is not a WAV file`);
  let at = 12;
  let fmt;
  let data;
  while (at + 8 <= buf.length) {
    const id = buf.toString('ascii', at, at + 4);
    const size = buf.readUInt32LE(at + 4);
    const body = buf.subarray(at + 8, Math.min(buf.length, at + 8 + size));
    if (id === 'fmt ') {
      fmt = { format: body.readUInt16LE(0), channels: body.readUInt16LE(2), rate: body.readUInt32LE(4), bits: body.readUInt16LE(14) };
    }
    if (id === 'data') data = body;
    at += 8 + size + (size % 2);
  }
  assert.deepEqual(fmt && [fmt.format, fmt.channels, fmt.rate, fmt.bits], [1, 1, 16000, 16], `${file}: expected 16 kHz mono PCM16`);
  return data;
}

function wavOf(pcm) {
  const header = Buffer.alloc(44);
  header.write('RIFF', 0);
  header.writeUInt32LE(36 + pcm.length, 4);
  header.write('WAVE', 8);
  header.write('fmt ', 12);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(16000, 24);
  header.writeUInt32LE(32000, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write('data', 36);
  header.writeUInt32LE(pcm.length, 40);
  return Buffer.concat([header, pcm]);
}

// Shell-safe single-quoted path.
const quote = s => `'${String(s).replace(/'/g, `'\\''`)}'`;

// The wrapper: atorie passes `--mic default` (and `--model` when a model file is present). Both are
// replaced by the WAV, so the real atorie-voice runs unchanged apart from its input.
function wrapperScript(realVoice, wav) {
  return `#!/bin/sh
# TEST ONLY: stands in for atorie-voice and feeds a WAV file instead of the microphone.
model=
while [ $# -gt 0 ]; do
  case "$1" in
    --model) model="$2"; shift 2 ;;
    *) shift ;;
  esac
done
if [ -n "$model" ]; then
  exec ${quote(realVoice)} --wav ${quote(wav)} --model "$model"
fi
exec ${quote(realVoice)} --wav ${quote(wav)}
`;
}

// Every process this run started has the temp folder in its command line (atorie, atorie-voice,
// Chrome and its helpers), so searching the process table finds anything left behind.
function processesMentioning(text) {
  const out = spawnSync('ps', ['-axww', '-o', 'pid=,command='], { encoding: 'utf8' }).stdout || '';
  return out.split('\n').filter(line => line.includes(text));
}

async function waitFor(check, { timeout = 10_000, every = 25, what = 'condition' } = {}) {
  const until = Date.now() + timeout;
  for (;;) {
    const value = await check();
    if (value) return value;
    if (Date.now() > until) throw new Error(`timed out waiting for ${what}`);
    await new Promise(resolve => setTimeout(resolve, every));
  }
}

// Logs every WebSocket message in the page, tagged by which socket it came from, with both clocks:
// wall time (`at`) and page time (`pt`). Page time advances only while frames are drawn, as the overlay's
// own voice ease does, so the page's mouth and the messages are compared on the same clock.
const LOG_SOCKETS = `(() => {
  let pageTime = 0;
  let last = null;
  const frame = t => {
    if (last !== null) pageTime += Math.min(0.05, (t - last) / 1000);
    last = t;
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);
  const Native = window.WebSocket;
  window.__log = [];
  window.__pageTime = () => pageTime;
  window.WebSocket = function (url, protocols) {
    const role = String(url).includes('role=panel') ? 'panel' : 'overlay';
    const ws = protocols === undefined ? new Native(url) : new Native(url, protocols);
    ws.addEventListener('open', () => window.__log.push({ at: Date.now(), pt: pageTime, role, open: true }));
    ws.addEventListener('message', e => window.__log.push({ at: Date.now(), pt: pageTime, role, data: String(e.data) }));
    return ws;
  };
  window.WebSocket.prototype = Native.prototype;
})();`;

async function startChrome(profile) {
  const chrome = spawn(chromePath, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`,
    '--window-size=1100,760', '--hide-scrollbars', '--force-device-scale-factor=1', '--no-first-run', '--no-default-browser-check',
    process.platform === 'darwin' ? '--use-angle=metal' : '--enable-unsafe-swiftshader', 'about:blank'], { stdio: 'ignore' });
  const port = await waitFor(async () => {
    if (chrome.exitCode !== null) throw new Error(`Chrome exited with code ${chrome.exitCode}`);
    try {
      const first = (await readFile(path.join(profile, 'DevToolsActivePort'), 'utf8')).split('\n')[0];
      return Number(first) || null;
    } catch {
      return null;
    }
  }, { timeout: 30_000, every: 100, what: 'Chrome to start' });
  const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
  const page = targets.find(t => t.type === 'page');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; });
  let id = 0;
  const waiting = new Map();
  ws.onmessage = e => {
    const m = JSON.parse(e.data);
    if (m.id && waiting.has(m.id)) {
      waiting.get(m.id)(m);
      waiting.delete(m.id);
    }
  };
  const call = (method, params = {}) => new Promise((resolve, reject) => {
    const n = ++id;
    waiting.set(n, m => (m.error ? reject(new Error(m.error.message)) : resolve(m)));
    ws.send(JSON.stringify({ id: n, method, params }));
  });
  const evalJs = async expression => {
    const r = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
    if (r.result.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails));
    return r.result.result.value;
  };
  await call('Page.enable');
  await call('Runtime.enable');
  await call('Network.enable');
  // The page must not depend on the network: fonts are blocked, the character is local.
  await call('Network.setBlockedURLs', { urls: ['https://fonts.googleapis.com/*', 'https://fonts.gstatic.com/*'] });
  await call('Page.addScriptToEvaluateOnNewDocument', { source: LOG_SOCKETS });
  await call('Emulation.setDeviceMetricsOverride', { width: 1100, height: 760, deviceScaleFactor: 1, mobile: false });
  return {
    evalJs,
    call,
    close: async () => {
      ws.close();
      chrome.kill('SIGTERM');
      await new Promise(resolve => {
        if (chrome.exitCode !== null) return resolve();
        const timer = setTimeout(() => { chrome.kill('SIGKILL'); resolve(); }, 3000);
        chrome.once('exit', () => { clearTimeout(timer); resolve(); });
      });
    },
  };
}

const unit = n => typeof n === 'number' && Number.isFinite(n) && n >= 0 && n <= 1;

// The overlay's mouth messages that arrived in page time [from, to]. Each one is checked against the protocol,
// so a malformed message fails here rather than looking like a page bug.
function mouthMessages(log, from, to = Infinity) {
  return log.filter(e => e.role === 'overlay' && e.m.t === 'mouth' && e.pt >= from && e.pt <= to).map(e => {
    const { open, v } = e.m;
    const sum = Array.isArray(v) ? v.reduce((a, b) => a + b, 0) : NaN;
    assert.ok(unit(open) && Array.isArray(v) && v.length === 5 && v.every(unit) && Math.abs(sum - 1) <= 0.011,
      `invalid mouth message ${JSON.stringify(e.m)}`);
    return e;
  });
}

// What the overlay was told, from its mouth messages: speech runs from the first open message to the last one,
// and the mouth is closed from the first message of the final run that stays at or below SPEAKING. The last
// message must say closed. Null until the messages say so.
function mouthWindows(msgs) {
  if (msgs.length === 0 || msgs.at(-1).m.open !== 0) return null;
  const lastOpen = msgs.findLastIndex(e => e.m.open > SPEAKING);
  if (lastOpen < 0) return null;
  return { first: msgs.find(e => e.m.open > SPEAKING), last: msgs[lastOpen], closed: msgs[lastOpen + 1] };
}

// The open values the page can still be easing toward at page time `at`: the message in force LOOKBACK before
// `at` (or the closed mouth from before the first message), and every message that arrived since. The page's
// ease is a weighted average of these targets, so its mouth lies within their range, up to a small residue.
function valuesInForce(msgs, at) {
  const cut = at - LOOKBACK;
  let base = 0; // the overlay's mouth starts closed
  let i = 0;
  for (; i < msgs.length && msgs[i].pt <= cut; i++) base = msgs[i].m.open;
  const values = [base];
  for (; i < msgs.length && msgs[i].pt <= at; i++) values.push(msgs[i].m.open);
  return { min: Math.min(...values), max: Math.max(...values) };
}

// Every sample is compared with the messages in force at its time. Returns the ones the page's mouth
// falls outside, so a failure shows the time and the values. Also returns how many samples with an open
// message in force were judged, so a check cannot pass by judging nothing.
function judgeMouth(samples, msgs) {
  const outside = [];
  let openJudged = 0;
  for (const s of samples) {
    const { min, max } = valuesInForce(msgs, s.pt);
    if (max > SPEAKING) openJudged++;
    if (s.mouth < min - TOL || s.mouth > max + TOL) outside.push({ ...s, min, max });
  }
  return { outside, openJudged };
}

test('a first start takes the token from the old Mope settings and leaves that file as it was', {
  skip: process.platform === 'win32' && 'runs on the dev machine only',
  timeout: 600_000,
}, async t => {
  const host = buildHostPrograms();
  const home = await mkdtemp(path.join(os.tmpdir(), 'atorie-import-'));
  let server;
  t.after(async () => {
    server?.kill('SIGKILL');
    await rm(home, { recursive: true, force: true });
  });
  // where the programs keep settings under this HOME
  const folder = name => process.platform === 'darwin'
    ? path.join(home, 'Library', 'Application Support', name)
    : path.join(home, '.config', name);
  const old = await readFile(path.join(appDir, 'atorie/tests/fixtures/settings-v1.json'));
  await mkdir(folder('mope'), { recursive: true });
  await writeFile(path.join(folder('mope'), 'settings.json'), old);

  server = spawn(host.atorie, ['--port', String(await freePort())], {
    env: { ...process.env, HOME: home, XDG_CONFIG_HOME: path.join(home, '.config') },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let out = '';
  server.stdout.on('data', d => { out += d; });
  const token = await waitFor(() => out.match(/token=([0-9a-f]+)/)?.[1], { timeout: 20_000, what: 'atorie to print its URL' });

  assert.equal(token, JSON.parse(old).token);
  assert.equal(JSON.parse(await readFile(path.join(folder('atorie'), 'settings.json'), 'utf8')).token, token);
  assert.deepEqual(await readFile(path.join(folder('mope'), 'settings.json')), old);
});

test('real atorie and atorie-voice on a WAV drive the overlay mouth, and voice off stops everything', {
  skip: process.platform === 'win32' && 'runs on the dev machine only',
  timeout: 240_000,
}, async t => {
  assert.ok(chromePath, 'no Chrome-family browser found: run inside `nix develop` or set CHROME');
  const host = buildHostPrograms();

  const root = await mkdtemp(path.join(os.tmpdir(), 'atorie-e2e-'));
  let atorie;
  let chrome;
  t.after(async () => {
    if (chrome) await chrome.close();
    if (atorie && atorie.exitCode === null) {
      atorie.kill('SIGTERM');
      await waitFor(() => atorie.exitCode !== null || atorie.signalCode !== null, { timeout: 3000 }).catch(() => atorie.kill('SIGKILL'));
    }
    // atorie-voice must end once its stdin closes; give it a moment, then fail if anything is left.
    const left = await waitFor(async () => processesMentioning(root).length === 0, { timeout: 5000, what: 'no processes left' })
      .then(() => [], () => processesMentioning(root));
    await rm(root, { recursive: true, force: true });
    assert.deepEqual(left, [], 'processes left running after the test');
  });

  // Speech from three committed fixtures, then silence.
  const speech = Buffer.concat(['slt-0001.wav', 'bdl-0002.wav', 'slt-0003.wav'].map(f => pcmOf(path.join(clips, f))));
  const silence = Buffer.alloc(SILENCE_MS * 32);
  const wav = path.join(root, 'speech-then-silence.wav');
  await writeFile(wav, wavOf(Buffer.concat([speech, silence])));

  // The program atorie runs as `atorie-voice` sits beside atorie, so atorie is copied into a temp folder with it.
  const bin = path.join(root, 'bin');
  await mkdir(bin);
  await copyFile(host.atorie, path.join(bin, 'atorie'));
  await chmod(path.join(bin, 'atorie'), 0o755);
  await writeFile(path.join(bin, 'atorie-voice'), wrapperScript(host.voice, wav));
  await chmod(path.join(bin, 'atorie-voice'), 0o755);

  const home = path.join(root, 'home');
  const port = await freePort();
  atorie = spawn(path.join(bin, 'atorie'), ['--port', String(port)], {
    env: { ...process.env, HOME: home, XDG_CONFIG_HOME: path.join(home, '.config') },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  let atorieOut = '';
  let atorieErr = '';
  atorie.stdout.on('data', d => { atorieOut += d; });
  atorie.stderr.on('data', d => { atorieErr += d; });
  const token = await waitFor(() => {
    const m = atorieOut.match(/token=([A-Za-z0-9_-]+)/);
    return m && m[1];
  }, { timeout: 20_000, what: 'atorie to print its URL' }).catch(e => {
    throw new Error(`${e.message}\nstdout: ${atorieOut}\nstderr: ${atorieErr}`);
  });
  // The settings file must be in the temp HOME, never the user's real one.
  const settingsDir = path.join(home, 'Library', 'Application Support', 'atorie');
  const settingsDirLinux = path.join(home, '.config', 'atorie');
  assert.ok(existsSync(settingsDir) || existsSync(settingsDirLinux), 'settings were not written to the temp HOME');

  chrome = await startChrome(path.join(root, 'chrome'));
  const { evalJs } = chrome;
  const pageUrl = `http://127.0.0.1:${port}/?stream&token=${token}`;
  await chrome.call('Page.navigate', { url: pageUrl });
  await waitFor(async () => evalJs('document.readyState === "complete" && !!window.buddy && typeof window.buddy.picture === "function"'),
    { timeout: 30_000, every: 100, what: 'overlay page' });
  await waitFor(async () => evalJs('window.__log.some(e => e.role === "overlay" && e.open)'), { what: 'overlay socket open' });
  await waitFor(async () => evalJs('window.__log.some(e => e.role === "overlay" && (e.data || "").includes(\'"t":"state"\'))'), { what: 'overlay state' });

  // The panel's socket is opened from the page, so its Origin is the server's own.
  await evalJs(`window.__panel = new WebSocket("ws://127.0.0.1:${port}/ws?token=${token}&role=panel")`);
  await waitFor(async () => evalJs('window.__log.some(e => e.role === "panel" && e.open)'), { what: 'panel socket open' });
  const messagesOf = role => evalJs(`window.__log.filter(e => e.role === ${JSON.stringify(role)} && e.data)`
    + '.map(e => ({ at: e.at, pt: e.pt, role: e.role, m: JSON.parse(e.data) }))');
  const panelState = async () => (await messagesOf('panel')).filter(e => e.m.t === 'state').at(-1)?.m;
  await waitFor(async () => (await panelState()) !== undefined, { what: 'panel state' });
  assert.equal((await panelState()).voice, false, 'voice must be off at launch');

  // One reading of the page's mouth, and its page time, taken in the same frame.
  const POSE = '(() => { const p = window.buddy.picture().pose; return { mouth: p.mouth, mood: p.mood, level: p.level, pt: window.__pageTime() }; })()';
  // Samples the page's mouth (what OBS would draw) until `done` says so. Returns false if it gave up first
  // (WAIT of wall time); the caller's assertions then say what is missing.
  async function sampleUntil(samples, done) {
    const until = Date.now() + WAIT;
    for (;;) {
      samples.push(await evalJs(POSE));
      if (await done()) return true;
      if (Date.now() > until) return false;
    }
  }
  // Progress is any new mouth or meter message. No progress for STALL of wall time means the run has stopped.
  let progressCount = -1;
  let lastProgress = Date.now();
  const stalled = count => {
    if (count !== progressCount) {
      progressCount = count;
      lastProgress = Date.now();
    }
    return Date.now() - lastProgress > STALL;
  };
  // The overlay's own record of voice being switched off, after `from`. Only that message hushes the mouth.
  const overlayOff = from => waitFor(async () => (await messagesOf('overlay')).find(e => e.m.t === 'state' && e.m.voice === false && e.pt >= from),
    { timeout: 5000, what: 'overlay to hear voice off' });

  // Turn voice on, and wait for atorie-voice to say it has opened the WAV.
  await evalJs('window.__panel.send(JSON.stringify({ t: "voice", on: true }))');
  const ready = await waitFor(async () => (await messagesOf('panel')).find(e => e.m.t === 'ready'), { timeout: WAIT, what: 'atorie-voice ready' });
  assert.ok(['model', 'basic'].includes(ready.m.emotion), `unexpected emotion mode: ${ready.m.emotion}`);

  // Run 1: sample until the messages say the mouth closed after speech and the page has had time to follow.
  // The run is given up only when the messages stop making progress, never after a fixed time.
  const readyWall = Date.now(); // for the diagnostics only, never for a window or a cutoff
  const run1 = [];
  const done1 = await sampleUntil(run1, async () => {
    const msgs = mouthMessages(await messagesOf('overlay'), ready.pt);
    const meterCount = (await messagesOf('panel')).filter(e => e.m.t === 'meter').length;
    const w = mouthWindows(msgs);
    if (w) return run1.at(-1).pt >= w.closed.pt + FOLLOW + SETTLE;
    return stalled(msgs.length + meterCount);
  });
  const msgs1 = mouthMessages(await messagesOf('overlay'), ready.pt);
  const w1 = mouthWindows(msgs1);
  assert.ok(msgs1.some(e => e.m.open > SPEAKING), 'the mouth was never open: the overlay heard no speech');
  assert.ok(w1, 'the overlay was not told the mouth closed after the speech (the last mouth message is open or none closes it)');
  assert.ok(done1, `the page did not follow the speech to its close within ${WAIT / 1000} s`);

  // Open in speech: between the first and last open message, each sample is compared with the messages in force.
  // The check only counts if it judged many speech samples with an open message in force.
  const speechRun = run1.filter(s => s.pt >= w1.first.pt + 0.3 && s.pt <= w1.last.pt - 0.3);
  const speechMouth = speechRun.map(s => s.mouth);
  const openShare = speechMouth.filter(m => m > SPEAKING).length / speechMouth.length;
  const peak = Math.max(...speechMouth);
  assert.ok(speechMouth.length > 20, 'too few samples during speech');
  assert.ok(openShare >= 0.2, `mouth open for only ${(openShare * 100).toFixed(0)}% of speech`);
  assert.ok(peak >= 0.3, `mouth peaked at only ${peak.toFixed(2)} during speech`);
  const speechJudged = judgeMouth(speechRun, msgs1);
  assert.ok(speechJudged.openJudged >= Math.max(20, speechRun.length / 2),
    `only ${speechJudged.openJudged} of ${speechRun.length} speech samples were compared with an open message`);
  assert.equal(speechJudged.outside.length, 0, `mouth did not match the messages in speech: ${JSON.stringify(speechJudged.outside[0])}`);

  // Closed in silence: once the messages say closed, the page's mouth closes within FOLLOW and stays closed.
  const quiet = run1.filter(s => s.pt >= w1.closed.pt + FOLLOW);
  const silencePeak = Math.max(...quiet.map(s => s.mouth));
  assert.ok(quiet.length > 10, 'too few samples in silence');
  assert.ok(silencePeak < SHUT, `mouth still open in silence (peak ${silencePeak.toFixed(3)}, messages closed at page ${w1.closed.pt.toFixed(2)} s)`);

  // The page follows the messages everywhere, speech and silence alike.
  const followed = judgeMouth(run1, msgs1);
  assert.equal(followed.outside.length, 0, `mouth did not follow the messages: ${JSON.stringify(followed.outside[0])}`);

  // The audio path really ran: the panel's meter heard speech while the mouth was open, and none long after it closed.
  const meter = (await messagesOf('panel')).filter(e => e.pt >= ready.pt && e.m.t === 'meter');
  const heard = meter.filter(e => e.m.speech && e.pt >= w1.first.pt && e.pt <= w1.last.pt).length;
  const heardAfter = meter.filter(e => e.m.speech && e.pt > w1.last.pt + 1.0).length;
  assert.ok(heard > 0, 'meter never heard speech');
  assert.equal(heardAfter, 0, 'meter heard speech after the mouth closed');

  // Voice off: the child must be gone before `state` says voice is off, and the overlay hushes its mouth.
  await evalJs('window.__panel.send(JSON.stringify({ t: "voice", on: false }))');
  const off1 = await overlayOff(ready.pt);
  await waitFor(async () => (await panelState())?.voice === false, { timeout: 5000, what: 'state voice false' });
  assert.deepEqual(processesMentioning(`--wav ${wav}`), [], 'atorie-voice still running after voice was switched off');
  const afterOff = [];
  const offDone = await sampleUntil(afterOff, async () => afterOff.at(-1).pt >= off1.pt + FOLLOW + SETTLE);
  assert.ok(offDone, `the page did not reach ${FOLLOW + SETTLE} s of page time after voice off within ${WAIT / 1000} s`);
  const shutAfterOff = afterOff.filter(s => s.pt >= off1.pt + FOLLOW);
  assert.ok(shutAfterOff.every(s => s.mouth < SHUT), `mouth still open after voice off (${Math.max(...shutAfterOff.map(s => s.mouth)).toFixed(3)})`);
  const lastOff = afterOff.at(-1);
  assert.equal(lastOff.mood, 'neutral', 'mood not neutral after voice off');
  assert.equal(lastOff.level, 0, 'mood level not zero after voice off');

  // Mood messages: each one must be a valid mood with an in-range level, or there are none. The test does not
  // judge which mood it is; that accuracy is measured elsewhere (docs/plans/voice.md, section 5).
  const panelAll = await messagesOf('panel');
  for (const { m } of panelAll.filter(e => e.m.t === 'mood')) {
    assert.ok(VALID_MOODS.includes(m.mood), `invalid mood ${JSON.stringify(m)}`);
    assert.ok(m.level >= 0 && m.level <= 1, `mood level out of range ${JSON.stringify(m)}`);
  }
  const faults = panelAll.filter(e => e.m.t === 'fault').map(e => e.m.code);
  assert.ok(faults.every(code => code === 'none' || code === 'silent'), `unexpected faults ${JSON.stringify(faults)}`);

  const runPage = run1.at(-1).pt - ready.pt;
  const runWall = (Date.now() - readyWall) / 1000;
  t.diagnostic(`run 1: samples ${run1.length}; speech open ${(openShare * 100).toFixed(0)}% of ${speechMouth.length}, peak ${peak.toFixed(2)}; `
    + `speech samples compared with open messages ${speechJudged.openJudged} of ${speechRun.length}; `
    + `silence peak ${silencePeak.toFixed(3)}; messages closed at +${((w1.closed.at - ready.at) / 1000).toFixed(2)} s wall, `
    + `page +${(w1.closed.pt - ready.pt).toFixed(2)} s; page time ${runPage.toFixed(1)} s in ${runWall.toFixed(1)} s wall`);
  t.diagnostic(`faults ${JSON.stringify(faults)}; moods ${panelAll.filter(e => e.m.t === 'mood').length}; meter ${meter.length}; ready ${ready.m.emotion}`);

  // Run 2: hush in the middle of speech. The first run stopped after silence, where the mouth was already shut,
  // so it cannot show that the overlay closes an open mouth. Run again, and switch voice off once the mouth is open.
  const readyCount = panelAll.filter(e => e.m.t === 'ready').length;
  await evalJs('window.__panel.send(JSON.stringify({ t: "voice", on: true }))');
  const ready2 = await waitFor(async () => (await messagesOf('panel')).filter(e => e.m.t === 'ready')[readyCount],
    { timeout: WAIT, what: 'second atorie-voice ready' });
  const run2 = [];
  let beforeStop;
  await waitFor(async () => {
    run2.push(await evalJs(POSE));
    const last = run2.at(-1);
    if (last.mouth > 0.3) beforeStop = last;
    return beforeStop;
  }, { timeout: WAIT, what: 'mouth open during speech in the second run' });
  // Keep sampling while speech plays, so the open mouth is compared with messages over a span, not a single sample.
  const beforeSpan = await sampleUntil(run2, async () => run2.at(-1).pt >= beforeStop.pt + 0.5);
  assert.ok(beforeSpan, `the mouth did not stay open for 0.5 s of page time before the stop within ${WAIT / 1000} s`);
  await evalJs('window.__panel.send(JSON.stringify({ t: "voice", on: false }))');
  const off2 = await overlayOff(ready2.pt);
  await waitFor(async () => (await panelState())?.voice === false, { timeout: 5000, what: 'second state voice false' });
  assert.deepEqual(processesMentioning(`--wav ${wav}`), [], 'atorie-voice still running after the mid-speech stop');
  const stopDone = await sampleUntil(run2, async () => run2.at(-1).pt >= off2.pt + FOLLOW + SETTLE);
  assert.ok(stopDone, `the page did not reach ${FOLLOW + SETTLE} s of page time after the stop within ${WAIT / 1000} s`);

  // Before the stop the page follows the second run's messages; after it, the mouth only goes down and is shut.
  const msgs2 = mouthMessages(await messagesOf('overlay'), ready2.pt, off2.pt);
  assert.ok(beforeStop.mouth > 0.3, 'the mouth was not open when voice was stopped');
  const lagging2 = judgeMouth(run2.filter(s => s.pt < off2.pt), msgs2);
  assert.equal(lagging2.outside.length, 0, `second run: mouth did not match the messages: ${JSON.stringify(lagging2.outside[0])}`);
  assert.ok(lagging2.openJudged >= 10, `second run: only ${lagging2.openJudged} samples were compared with an open message`);
  // Strictly after the stop's page time: a sample at that same time may still have been read before the overlay hushed.
  const afterStop = run2.filter(s => s.pt > off2.pt);
  for (let i = 1; i < afterStop.length; i++) {
    assert.ok(afterStop[i].mouth <= afterStop[i - 1].mouth + 1e-9,
      `mouth opened again after a mid-speech stop (${afterStop[i - 1].mouth.toFixed(3)} then ${afterStop[i].mouth.toFixed(3)})`);
  }
  const shutAfterStop = afterStop.filter(s => s.pt >= off2.pt + FOLLOW);
  const openAfterStop = shutAfterStop.find(s => s.mouth >= SHUT);
  assert.ok(!openAfterStop, `mouth still open after a mid-speech stop (${openAfterStop?.mouth.toFixed(3)})`);
  const lastStop = afterStop.at(-1);
  assert.equal(lastStop.mood, 'neutral', 'mood not neutral after a mid-speech stop');
  assert.equal(lastStop.level, 0, 'mood level not zero after a mid-speech stop');
  t.diagnostic(`mid-speech stop at mouth ${beforeStop.mouth.toFixed(2)}; after stop peak ${Math.max(...afterStop.map(s => s.mouth)).toFixed(3)}`
    + `; wall ${((Date.now() - readyWall) / 1000).toFixed(1)} s since run 1 ready`);
});
