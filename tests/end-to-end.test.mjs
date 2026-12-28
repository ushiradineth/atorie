// End to end on the dev machine: the real `mope` server, the real `mope-voice` child fed a WAV file,
// and the real overlay page in headless Chrome. Checks that the mouth opens during speech, closes in
// silence and goes back to neutral when voice is switched off, and that voice is not running when off.
//
// Test-only pieces, never shipped: a shell wrapper named `mope-voice` in a temp folder, which mope
// starts instead of the real one. It drops mope's microphone arguments and runs the real `mope-voice`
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
const clips = path.join(appDir, 'mope-voice/tests/clips');
const chromePath = process.env.CHROME || [
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/Applications/Chromium.app/Contents/MacOS/Chromium',
].find(existsSync);

const VALID_MOODS = ['neutral', 'happy', 'hype', 'angry', 'sad', 'surprised'];
const SILENCE_MS = 2000;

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
  const run = spawnSync('cargo', ['build', '--locked', '-p', 'mope', '-p', 'mope-voice'], {
    cwd: appDir,
    encoding: 'utf8',
    timeout: 540_000,
  });
  assert.equal(run.status, 0, `cargo build failed:\n${run.stdout}\n${run.stderr}`);
  const dir = path.join(process.env.CARGO_TARGET_DIR || path.join(appDir, 'target'), 'debug');
  return { mope: path.join(dir, 'mope'), voice: path.join(dir, 'mope-voice') };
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

// The wrapper: mope passes `--mic default` (and `--model` when a model file is present). Both are
// replaced by the WAV, so the real mope-voice runs unchanged apart from its input.
function wrapperScript(realVoice, wav) {
  return `#!/bin/sh
# TEST ONLY: stands in for mope-voice and feeds a WAV file instead of the microphone.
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

// Every process this run started has the temp folder in its command line (mope, mope-voice,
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

// Logs every WebSocket message in the page, tagged by which socket it came from, with the page's clock.
const LOG_SOCKETS = `(() => {
  const Native = window.WebSocket;
  window.__log = [];
  window.WebSocket = function (url, protocols) {
    const role = String(url).includes('role=panel') ? 'panel' : 'overlay';
    const ws = protocols === undefined ? new Native(url) : new Native(url, protocols);
    ws.addEventListener('open', () => window.__log.push({ at: Date.now(), role, open: true }));
    ws.addEventListener('message', e => window.__log.push({ at: Date.now(), role, data: String(e.data) }));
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

test('real mope and mope-voice on a WAV drive the overlay mouth, and voice off stops everything', {
  skip: process.platform === 'win32' && 'runs on the dev machine only',
  timeout: 240_000,
}, async t => {
  assert.ok(chromePath, 'no Chrome-family browser found: run inside `nix develop` or set CHROME');
  const host = buildHostPrograms();

  const root = await mkdtemp(path.join(os.tmpdir(), 'mope-e2e-'));
  let mope;
  let chrome;
  t.after(async () => {
    if (chrome) await chrome.close();
    if (mope && mope.exitCode === null) {
      mope.kill('SIGTERM');
      await waitFor(() => mope.exitCode !== null || mope.signalCode !== null, { timeout: 3000 }).catch(() => mope.kill('SIGKILL'));
    }
    // mope-voice must end once its stdin closes; give it a moment, then fail if anything is left.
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
  const speechMs = speech.length / 32;
  const totalMs = speechMs + SILENCE_MS;

  // The program mope runs as `mope-voice` sits beside mope, so mope is copied into a temp folder with it.
  const bin = path.join(root, 'bin');
  await mkdir(bin);
  await copyFile(host.mope, path.join(bin, 'mope'));
  await chmod(path.join(bin, 'mope'), 0o755);
  await writeFile(path.join(bin, 'mope-voice'), wrapperScript(host.voice, wav));
  await chmod(path.join(bin, 'mope-voice'), 0o755);

  const home = path.join(root, 'home');
  const port = await freePort();
  mope = spawn(path.join(bin, 'mope'), ['--port', String(port)], {
    env: { ...process.env, HOME: home, XDG_CONFIG_HOME: path.join(home, '.config') },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  let mopeOut = '';
  let mopeErr = '';
  mope.stdout.on('data', d => { mopeOut += d; });
  mope.stderr.on('data', d => { mopeErr += d; });
  const token = await waitFor(() => {
    const m = mopeOut.match(/token=([A-Za-z0-9_-]+)/);
    return m && m[1];
  }, { timeout: 20_000, what: 'mope to print its URL' }).catch(e => {
    throw new Error(`${e.message}\nstdout: ${mopeOut}\nstderr: ${mopeErr}`);
  });
  // The settings file must be in the temp HOME, never the user's real one.
  const settingsDir = path.join(home, 'Library', 'Application Support', 'mope');
  const settingsDirLinux = path.join(home, '.config', 'mope');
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
  const panelLog = () => evalJs('window.__log.filter(e => e.role === "panel" && e.data).map(e => ({ at: e.at, m: JSON.parse(e.data) }))');
  const state = async () => (await panelLog()).filter(e => e.m.t === 'state').at(-1)?.m;
  await waitFor(async () => (await state()) !== undefined, { what: 'panel state' });
  assert.equal((await state()).voice, false, 'voice must be off at launch');

  // Turn voice on, and wait for mope-voice to say it has opened the WAV.
  await evalJs('window.__panel.send(JSON.stringify({ t: "voice", on: true }))');
  const ready = await waitFor(async () => (await panelLog()).find(e => e.m.t === 'ready'), { timeout: 20_000, what: 'mope-voice ready' });
  const t0 = ready.at;
  assert.ok(['model', 'basic'].includes(ready.m.emotion), `unexpected emotion mode: ${ready.m.emotion}`);

  // Sample the page's own mouth (what OBS would draw) until the WAV has finished and a little more.
  const samples = [];
  while (Date.now() - t0 < totalMs + 500) {
    const [mouth, mood, level] = await evalJs('(() => { const p = window.buddy.picture().pose; return [p.mouth, p.mood, p.level]; })()');
    samples.push({ t: Date.now() - t0, mouth, mood, level });
  }

  // Voice off: the child must be gone before `state` says voice is off.
  await evalJs('window.__panel.send(JSON.stringify({ t: "voice", on: false }))');
  await waitFor(async () => (await state())?.voice === false, { timeout: 5000, what: 'state voice false' });
  assert.deepEqual(processesMentioning(`--wav ${wav}`), [], 'mope-voice still running after voice was switched off');
  const after = [];
  for (let i = 0; i < 12; i++) {
    const [mouth, mood, level] = await evalJs('(() => { const p = window.buddy.picture().pose; return [p.mouth, p.mood, p.level]; })()');
    after.push({ mouth, mood, level });
    await new Promise(resolve => setTimeout(resolve, 40));
  }

  // Mood messages: each one must be a valid mood with an in-range level, or there are none. The test does not
  // judge which mood it is; that accuracy is measured elsewhere (docs/plans/voice.md, section 5).
  const messages = await panelLog();
  for (const { m } of messages.filter(e => e.m.t === 'mood')) {
    assert.ok(VALID_MOODS.includes(m.mood), `invalid mood ${JSON.stringify(m)}`);
    assert.ok(m.level >= 0 && m.level <= 1, `mood level out of range ${JSON.stringify(m)}`);
  }
  const faults = messages.filter(e => e.m.t === 'fault').map(e => e.m.code);
  const meter = messages.filter(e => e.m.t === 'meter');

  // Timeline, in ms from the WAV start: speech runs 0 to speechMs, silence after it.
  const mouthIn = (from, to) => samples.filter(s => s.t >= from && s.t <= to).map(s => s.mouth);
  const speechMouth = mouthIn(300, speechMs - 300);
  const silenceMouth = mouthIn(speechMs + 1000, totalMs);
  const openShare = speechMouth.filter(m => m > 0.08).length / speechMouth.length;
  const peak = Math.max(...speechMouth);
  const silencePeak = Math.max(...silenceMouth);
  t.diagnostic(`samples ${samples.length}; speech ${speechMs} ms; mouth open ${(openShare * 100).toFixed(0)}% of speech, peak ${peak.toFixed(2)}; silence peak ${silencePeak.toFixed(3)}`);
  t.diagnostic(`faults ${JSON.stringify(faults)}; moods ${messages.filter(e => e.m.t === 'mood').length}; meter ${meter.length}; ready ${ready.m.emotion}`);

  assert.ok(speechMouth.length > 20, 'too few samples during speech');
  assert.ok(openShare >= 0.2, `mouth open for only ${(openShare * 100).toFixed(0)}% of speech`);
  assert.ok(peak >= 0.3, `mouth peaked at only ${peak.toFixed(2)} during speech`);
  assert.ok(silenceMouth.length > 10, 'too few samples during silence');
  assert.ok(silencePeak < 0.05, `mouth still open in silence (peak ${silencePeak.toFixed(3)})`);

  // The audio path really ran: the panel's meter heard speech in the speech part and none in the silence.
  const heard = meter.filter(e => e.m.speech && e.at - t0 >= 300 && e.at - t0 <= speechMs - 300).length;
  const heardSilence = meter.filter(e => e.m.speech && e.at - t0 >= speechMs + 1000 && e.at - t0 <= totalMs).length;
  assert.ok(heard > 0, 'meter never heard speech');
  assert.equal(heardSilence, 0, 'meter heard speech in the silence');

  // Hush: the overlay closes its mouth and drops the voice mood.
  const last = after.at(-1);
  assert.ok(last.mouth < 0.02, `mouth still open after voice off (${last.mouth})`);
  assert.equal(last.mood, 'neutral', 'mood not neutral after voice off');
  assert.equal(last.level, 0, 'mood level not zero after voice off');
  assert.ok(faults.every(code => code === 'none' || code === 'silent'), `unexpected faults ${JSON.stringify(faults)}`);

  // Hush in the middle of speech. The first run stopped after silence, where the mouth was already shut,
  // so it cannot show that the overlay closes an open mouth. Run again, and switch voice off once the mouth is open.
  const readyCount = (await panelLog()).filter(e => e.m.t === 'ready').length;
  await evalJs('window.__panel.send(JSON.stringify({ t: "voice", on: true }))');
  await waitFor(async () => (await panelLog()).filter(e => e.m.t === 'ready').length > readyCount, { timeout: 20_000, what: 'second mope-voice ready' });
  const sample = () => evalJs('(() => { const p = window.buddy.picture().pose; return [p.mouth, p.mood, p.level]; })()');
  let beforeStop;
  await waitFor(async () => {
    const [mouth, mood, level] = await sample();
    if (mouth > 0.3) beforeStop = { mouth, mood, level };
    return beforeStop;
  }, { timeout: 8000, what: 'mouth open during speech in the second run' });
  await evalJs('window.__panel.send(JSON.stringify({ t: "voice", on: false }))');
  await waitFor(async () => (await state())?.voice === false, { timeout: 5000, what: 'second state voice false' });
  assert.deepEqual(processesMentioning(`--wav ${wav}`), [], 'mope-voice still running after the mid-speech stop');
  // The overlay eases the mouth shut (about 50 ms), so judge the end of the window, and check it never reopens.
  const closing = [];
  for (let i = 0; i < 20; i++) {
    const [mouth, mood, level] = await sample();
    closing.push({ mouth, mood, level });
    await new Promise(resolve => setTimeout(resolve, 40));
  }
  t.diagnostic(`mid-speech stop at mouth ${beforeStop.mouth.toFixed(2)}; after stop peak ${Math.max(...closing.map(c => c.mouth)).toFixed(3)}`);
  assert.ok(beforeStop.mouth > 0.3, 'the mouth was not open when voice was stopped');
  assert.ok(closing.at(-1).mouth < 0.02, `mouth still open after a mid-speech stop (${closing.at(-1).mouth.toFixed(3)})`);
  assert.ok(closing.every(c => c.mouth <= beforeStop.mouth + 1e-9), 'mouth opened again after a mid-speech stop');
  assert.equal(closing.at(-1).mood, 'neutral', 'mood not neutral after a mid-speech stop');
  assert.equal(closing.at(-1).level, 0, 'mood level not zero after a mid-speech stop');
});
