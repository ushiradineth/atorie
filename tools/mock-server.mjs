// Stand-in for the desktop app: serves the overlay and panel, relays settings, sends fake input,
// and speaks the voice protocol in docs/SPEC.md without opening a microphone. No dependencies.
//   node tools/mock-server.mjs     then open the printed URLs (the overlay URL is the OBS Browser Source)
//
// Env:
//   TRACKING=0    no fake input at all; `track` is refused, so the switches stay off (the app with tracking unavailable)
//   TRACKING=on   both switches start on (the old demo). Default: off, as in the app at every launch
//   VOICE=demo    with voice on, loops talking, every mood and laughter, so the character moves without a mic
//   CALIB_SPEED   calibration runs this many times faster (the tests use 20). Default 1: about 25 s, as in the app
//   CALIB_SAVE_MS after the last step the profile takes this long to fit, with no messages, then done. Default 0
//   SCENE, AMBIENT, SLEEP_AFTER, COLORS (JSON)   starting values
//
// Commands on stdin, one per line (the tests use them; you can type them too):
//   fault <code>|none     a fault the app would report (none clears it)
//   mode model|basic      the emotion mode the next voice start reports
//   refuse on|off         while on, turning voice on fails with an error
//   weak                  the next calibration's "talk" step is too quiet once and repeats
//   calibfail on|off      while on, a calibration ends "failed"
//   drop                  closes every socket, so pages must reconnect
//
// Protocol: docs/SPEC.md and docs/plans/atorie-v1.md. Validation mirrors app/atorie/src/config.rs and protocol.rs.
// Presets are kept in memory and /export serves one HTML file, as in the app.
import http from 'node:http';
import { createHash, randomBytes } from 'node:crypto';
import { realpathSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../overlay');
const port = Number(process.env.PORT || 4747);
const token = process.env.TOKEN || randomBytes(12).toString('hex');
const origins = [`http://127.0.0.1:${port}`, `http://localhost:${port}`];
const types = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.LICENSE': 'text/plain' };
const TRACKING_DISABLED = process.env.TRACKING === '0';
const DEMO = process.env.VOICE === 'demo';
const CALIB_SPEED = Number(process.env.CALIB_SPEED || 1);
const MAX_MESSAGE = 16 * 1024;
const clients = new Map(); // socket -> 'overlay' | 'panel'
const presets = new Map(); // name -> Config copy, in memory only

const ENUMS = {
  wear: ['shu', 'none', 'hoodie', 'beanie', 'nightcap', 'headset', 'aviator', 'catcap', 'lantern'],
  mood: ['auto', 'neutral', 'happy', 'angry', 'surprised', 'sad', 'hype', 'sleep'],
  scene: ['over', 'shop', 'room', 'clean'],
  ambient: ['rest', 'pretend'],
};
const PROPS = ['cat', 'coffee', 'lamp', 'table', 'mouse', 'kb'];
const VOICE_ALLOW = ['happy', 'hype', 'angry', 'sad', 'surprised', 'laugh'];
let config = {
  wear: 'shu', mood: 'auto', scene: process.env.SCENE || 'over', slant: 11,
  show: { cat: 1, coffee: 0, lamp: 0, table: 0, mouse: 1, kb: 1 },
  ambient: process.env.AMBIENT || 'rest', sleepAfter: Number(process.env.SLEEP_AFTER || 0), sensitivity: 1,
  voiceMouth: 1, voiceGate: -50, voiceMood: 1, voiceSense: 1, voiceHold: 4,
  voiceAllow: Object.fromEntries(VOICE_ALLOW.map(k => [k, 1])),
  colors: JSON.parse(process.env.COLORS || '{}'),
};
let live = { kb: process.env.TRACKING === 'on', mouse: process.env.TRACKING === 'on' };

// ---- voice: the same messages as the app, with fake audio. Nothing here opens a microphone.
// device ids look like the real ones (Windows endpoint ids). "default" is not a device: it means
// follow the system default, and it is the initial selection. The default flag marks the current system device.
const MICS = [
  { id: '{0.0.1.00000000}.{5d1c0f7e-2a3b-4c5d-8e9f-0a1b2c3d4e5f}', name: 'Microphone (USB Audio Device)', default: false },
  { id: '{0.0.1.00000000}.{9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d}', name: 'Headset Microphone (Realtek Audio)', default: true },
];
const SAVE_MS = Number(process.env.CALIB_SAVE_MS || 0); // time the profile takes to fit after the last step
const FAULTS = ['none', 'no_mic', 'lost', 'busy', 'denied', 'silent', 'model_bad'];
const SOURCE_FAULTS = ['no_mic', 'lost', 'busy', 'denied']; // these stop the mouth and mood; the others do not
const CALIB_STEPS = [['quiet', 3], ['talk', 10], ['aa', 2], ['ih', 2], ['ou', 2], ['ee', 2], ['oh', 2]];
const DEMO_PHASES = [
  { ms: 2000, talk: true, mood: 'neutral' },
  { ms: 1500, talk: true, mood: 'happy', level: .7, arousal: .5, valence: .6, laugh: true },
  { ms: 1500, talk: true, mood: 'happy', level: .8, arousal: .4, valence: .6 },
  { ms: 1500, talk: true, mood: 'hype', level: .9, arousal: .9, valence: 0 },
  { ms: 1500, talk: true, mood: 'angry', level: .8, arousal: .7, valence: -.6 },
  { ms: 1500, talk: false, mood: 'sad', level: .8, arousal: -.6, valence: -.7 },
  { ms: 1500, talk: true, mood: 'surprised', level: .9, arousal: .8, valence: .1 },
  { ms: 1500, talk: false, mood: 'neutral' },
];
const TICK = 50;
const round2 = x => Math.round(x * 100) / 100;
const neutral = () => ({ t: 'mood', mood: 'neutral', level: 0, arousal: 0, valence: 0 });
const voice = {
  on: false, mode: 'model', refuse: false, fault: 'none', ready: null, mood: neutral(), laugh: false,
  selected: 'default', mics: [], saved: false, weakNext: false, calibFail: false, calib: null, demo: null,
};

const FONT_LINK = '<link href="https://fonts.googleapis.com/css2?family=Grandstander:wght@500;700&display=swap" rel="stylesheet">';
const OPTIONS_TAG = '<script src="options.js"></script>';
const THREE_TAG = '<script src="vendor/three.min.js"></script>';
const MAIN_TAG = '<script>';
const bytes = (a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b));

// serde_json writes whole f64 values with a decimal part; keep /export's config JSON the same.
function rustFloat(n) {
  if (Object.is(n, -0)) return '-0.0';
  if (Number.isInteger(n)) return `${n}.0`;
  return String(n);
}
function sortedObject(obj, encodeValue) {
  return '{' + Object.keys(obj).sort(bytes).map(k => `${JSON.stringify(k)}:${encodeValue(obj[k])}`).join(',') + '}';
}
function configJson(c) {
  // field order matches app/atorie/src/config.rs; nested maps are BTreeMaps
  return '{' + [
    `"voiceMouth":${rustFloat(c.voiceMouth)}`,
    `"voiceGate":${rustFloat(c.voiceGate)}`,
    `"voiceMood":${c.voiceMood}`,
    `"voiceSense":${rustFloat(c.voiceSense)}`,
    `"voiceHold":${rustFloat(c.voiceHold)}`,
    `"voiceAllow":${sortedObject(c.voiceAllow, v => String(v))}`,
    `"wear":${JSON.stringify(c.wear)}`,
    `"mood":${JSON.stringify(c.mood)}`,
    `"scene":${JSON.stringify(c.scene)}`,
    `"slant":${rustFloat(c.slant)}`,
    `"show":${sortedObject(c.show, v => String(v))}`,
    `"ambient":${JSON.stringify(c.ambient)}`,
    `"sleepAfter":${c.sleepAfter}`,
    `"sensitivity":${rustFloat(c.sensitivity)}`,
    `"colors":${sortedObject(c.colors, v => JSON.stringify(v))}`,
  ].join(',') + '}';
}
function replaceOnce(text, needle, withText) {
  const parts = text.split(needle);
  const count = parts.length - 1;
  if (count !== 1) throw new Error(`expected exactly one ${needle}, found ${count}`);
  return parts[0] + withText + parts[1];
}
function inlineScript(code) {
  // The main script is found first; fail rather than escape, as export.rs does.
  if (code.replace(/[A-Z]/g, ch => ch.toLowerCase()).includes('</script')) {
    throw new Error('a script contains </script and cannot be inlined');
  }
  return `<script>${code}</script>`;
}
export function buildExport(page, options, three, config) {
  const json = configJson(config).replace(/</g, '\\u003c');
  let out = replaceOnce(page, FONT_LINK, '');
  out = replaceOnce(out, MAIN_TAG, `<script>window.ATORIE_EXPORT=${json};</script>\n${MAIN_TAG}`);
  out = replaceOnce(out, OPTIONS_TAG, inlineScript(options));
  out = replaceOnce(out, THREE_TAG, inlineScript(three));
  return out;
}
async function exportFile(url, res) {
  if (url.searchParams.get('token') !== token) return res.writeHead(403).end();
  try {
    const [page, options, three] = await Promise.all([
      readFile(path.join(root, 'index.html'), 'utf8'),
      readFile(path.join(root, 'options.js'), 'utf8'),
      readFile(path.join(root, 'vendor/three.min.js'), 'utf8'),
    ]);
    const body = buildExport(page, options, three, config);
    res.writeHead(200, {
      'content-type': 'text/html; charset=utf-8',
      'content-disposition': 'attachment; filename="atorie.html"',
    }).end(body);
  } catch (e) {
    console.error(`export failed: ${e.message}`);
    res.writeHead(500, { 'content-type': 'text/plain; charset=utf-8' }).end('could not build the export');
  }
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, origins[0]);
  if (url.pathname === '/export') return exportFile(url, res);
  const { pathname } = url;
  const rel = pathname === '/' ? '/index.html' : pathname === '/panel' ? '/panel.html' : decodeURIComponent(pathname);
  const file = path.resolve(root, '.' + rel);
  if (!file.startsWith(root + path.sep)) return res.writeHead(403).end();
  try { const body = await readFile(file); res.writeHead(200, { 'content-type': types[path.extname(file)] || 'application/octet-stream' }).end(body); }
  catch { res.writeHead(404).end(); }
});

server.on('upgrade', (req, socket) => {
  const url = new URL(req.url, origins[0]);
  // both checks matter: any website can try to open a socket to localhost
  if (url.pathname !== '/ws' || url.searchParams.get('token') !== token || !origins.includes(req.headers.origin)) return socket.end('HTTP/1.1 403 Forbidden\r\n\r\n');
  const role = url.searchParams.get('role') === 'panel' ? 'panel' : 'overlay';
  const accept = createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
  socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  clients.set(socket, role);
  socket.on('close', () => clients.delete(socket)).on('error', () => clients.delete(socket));
  readFrames(socket, text => onMessage(socket, role, text));
  for (const m of snapshot(role)) send(m, socket);
});

// reads masked client text frames; anything over 16 KB closes the socket, as the real server does
function readFrames(socket, onText) {
  let buf = Buffer.alloc(0);
  socket.on('data', chunk => {
    buf = Buffer.concat([buf, chunk]);
    while (buf.length >= 2) {
      const opcode = buf[0] & 15, masked = buf[1] & 128;
      let len = buf[1] & 127, off = 2;
      if (len === 126) { if (buf.length < 4) return; len = buf.readUInt16BE(2); off = 4; }
      else if (len === 127) { if (buf.length < 10) return; len = Number(buf.readBigUInt64BE(2)); off = 10; }
      if (len > MAX_MESSAGE) return socket.destroy();
      const key = masked ? buf.subarray(off, off + 4) : null;
      const start = off + (masked ? 4 : 0);
      if (buf.length < start + len) return;
      let payload = buf.subarray(start, start + len);
      if (key) payload = Buffer.from(payload.map((b, i) => b ^ key[i % 4]));
      buf = buf.subarray(start + len);
      if (opcode === 8) return socket.end();
      if (opcode === 1) onText(payload.toString('utf8'));
    }
  });
}

const error = message => ({ t: 'error', message });
const exactKeys = (m, keys) => Object.keys(m).every(k => keys.includes(k));
const stateMsg = () => ({ t: 'state', ...live, voice: voice.on });
const micsMsg = () => ({ t: 'mics', list: voice.mics, selected: voice.selected });
const configMsg = () => ({ t: 'config', ...config });
const presetNames = () => [...presets.keys()].sort(bytes);
const presetsMsg = () => ({ t: 'presets', names: presetNames() });
const noPreset = name => `there is no preset called ${name}`;

// what a socket gets when it connects: the same order as app/atorie/src/app.rs
function snapshot(role) {
  const out = [configMsg(), stateMsg()];
  if (voice.on) out.push(voice.mood, { t: 'laugh', on: voice.laugh });
  if (role === 'panel') {
    out.push(presetsMsg());
    if (voice.on && voice.ready) out.push(voice.ready);
    out.push({ t: 'fault', code: voice.fault }, micsMsg(), { t: 'voiceprofile', saved: voice.saved });
  }
  return out;
}

function onMessage(socket, role, text) {
  if (role !== 'panel') return; // overlay sockets are read only
  let m;
  try { m = JSON.parse(text); } catch { return send(error('unrecognised message'), socket); }
  if (!m || typeof m !== 'object' || Array.isArray(m)) return send(error('unrecognised message'), socket);
  if (m.t === 'set') {
    if (!m.patch || typeof m.patch !== 'object' || Array.isArray(m.patch)) return send(error('patch must be an object'), socket);
    const err = applyPatch(m.patch);
    if (err) return send(error(err), socket);
    emit(configMsg());
  } else if (m.t === 'track') {
    if (TRACKING_DISABLED) return send(error('tracking is off in the mock (TRACKING=0)'), socket);
    live = { kb: !!m.kb, mouse: !!m.mouse };
    emit(stateMsg());
    emit({ t: 'release' }, 'overlay'); // switching clears held keys, as the app does
  } else if (m.t === 'voice') {
    if (!exactKeys(m, ['t', 'on']) || typeof m.on !== 'boolean') return send(error('voice needs on: true or false'), socket);
    if (m.on && voice.refuse) return send(error('voice could not start'), socket);
    setVoice(m.on);
  } else if (m.t === 'mics') {
    if (!exactKeys(m, ['t'])) return send(error('unrecognised message'), socket);
    voice.mics = MICS;
    emit(micsMsg(), 'panel');
  } else if (m.t === 'mic') {
    if (!exactKeys(m, ['t', 'id']) || typeof m.id !== 'string' || !m.id) return send(error('mic needs an id'), socket);
    voice.selected = m.id;
    if (voice.on) restartVoice();
    emit(micsMsg(), 'panel');
  } else if (m.t === 'calibrate') {
    if (!exactKeys(m, ['t', 'op']) || !['start', 'cancel', 'reset'].includes(m.op)) return send(error('calibrate needs start, cancel or reset'), socket);
    if (m.op === 'start') {
      if (!voice.on) return send(error('turn voice on before calibrating'), socket);
      startCalib();
    } else if (m.op === 'cancel') {
      stopCalib();
    } else {
      stopCalib();
      voice.saved = false;
      if (voice.on) restartVoice();
      emit({ t: 'voiceprofile', saved: false }, 'panel');
    }
  } else if (m.t === 'preset') {
    if (!exactKeys(m, ['t', 'op', 'name']) || !['save', 'load', 'delete'].includes(m.op) || typeof m.name !== 'string') {
      return send(error('unrecognised message'), socket);
    }
    if (m.op === 'save') {
      const length = [...m.name].length;
      if (length < 1 || length > 40) return send(error('preset names must be 1 to 40 characters'), socket);
      presets.set(m.name, structuredClone(config));
      emit(presetsMsg(), 'panel');
    } else if (m.op === 'load') {
      if (!presets.has(m.name)) return send(error(noPreset(m.name)), socket);
      config = structuredClone(presets.get(m.name));
      emit(configMsg());
    } else {
      if (!presets.has(m.name)) return send(error(noPreset(m.name)), socket);
      presets.delete(m.name);
      emit(presetsMsg(), 'panel');
    }
  } else {
    send(error('unrecognised message'), socket);
  }
}

// Returns an error message and changes nothing if any field is invalid.
function applyPatch(patch) {
  const next = structuredClone(config);
  for (const [k, v] of Object.entries(patch)) {
    if (k in ENUMS) {
      if (!ENUMS[k].includes(v)) return `${k} is not a valid value`;
      next[k] = v;
    } else if (k === 'slant') {
      if (typeof v !== 'number' || v < -25 || v > 25) return 'slant must be between -25 and 25';
      next.slant = v;
    } else if (k === 'sleepAfter') {
      if (!Number.isInteger(v) || v < 0 || v > 600) return 'sleep timer must be between 0 and 600 seconds';
      next.sleepAfter = v;
    } else if (k === 'sensitivity') {
      if (typeof v !== 'number' || !(v >= 0.1 && v <= 5)) return 'sensitivity must be between 0.1 and 5';
      next.sensitivity = v;
    } else if (k === 'voiceMouth') {
      if (typeof v !== 'number' || !(v >= 0.3 && v <= 2)) return 'voiceMouth must be between 0.3 and 2';
      next.voiceMouth = v;
    } else if (k === 'voiceGate') {
      if (typeof v !== 'number' || !(v >= -70 && v <= -20)) return 'voiceGate must be between -70 and -20';
      next.voiceGate = v;
    } else if (k === 'voiceMood') {
      if (v !== 0 && v !== 1) return 'voiceMood must be 0 or 1';
      next.voiceMood = v;
    } else if (k === 'voiceSense') {
      if (typeof v !== 'number' || !(v >= 0.5 && v <= 2)) return 'voiceSense must be between 0.5 and 2';
      next.voiceSense = v;
    } else if (k === 'voiceHold') {
      if (typeof v !== 'number' || !(v >= 1 && v <= 20)) return 'voiceHold must be between 1 and 20';
      next.voiceHold = v;
    } else if (k === 'voiceAllow') {
      for (const [key, on] of Object.entries(v)) {
        if (!VOICE_ALLOW.includes(key) || ![0, 1].includes(on)) return `voice ${key} must be 0 or 1`;
        next.voiceAllow[key] = on;
      }
    } else if (k === 'show') {
      for (const [key, on] of Object.entries(v)) {
        if (!PROPS.includes(key) || ![0, 1].includes(on)) return `prop ${key} must be 0 or 1`;
        next.show[key] = on;
      }
    } else if (k === 'colors') {
      for (const [key, hex] of Object.entries(v)) {
        if (!/^[a-zA-Z.]{1,32}$/.test(key)) return `invalid colour key ${key}`;
        if (hex === null) delete next.colors[key];
        else if (/^#[0-9a-fA-F]{6}$/.test(hex)) next.colors[key] = hex.toLowerCase();
        else return `colour ${key} must be #rrggbb`;
      }
    } else {
      return `unknown setting ${k}`;
    }
  }
  config = next;
  return null;
}

function setVoice(on) {
  if (on === voice.on) return;
  if (!on) {
    stopCalib();
    voice.on = false;
    voice.ready = null;
    voice.mood = neutral();
    voice.laugh = false;
    voice.demo = null;
    emit({ t: 'hush' }, 'overlay');
    emit(stateMsg());
    return;
  }
  voice.on = true;
  voice.fault = 'none';
  emit({ t: 'fault', code: 'none' }, 'panel');
  voice.ready = { t: 'ready', emotion: voice.mode };
  voice.demo = DEMO ? { phase: -1, t: 0 } : null;
  emit(stateMsg());
  emit(voice.ready, 'panel');
}

// the real app stops and starts the child, so the overlay sees a hush and the panel sees the state change
function restartVoice() {
  setVoice(false);
  setVoice(true);
}

function setFault(code) {
  voice.fault = code;
  emit({ t: 'fault', code }, 'panel');
  if (SOURCE_FAULTS.includes(code) && voice.on) {
    stopCalib(); // a source loss cancels calibration and keeps the saved profile
    voice.mood = neutral();
    voice.laugh = false;
    emit(voice.mood);
    emit({ t: 'laugh', on: false });
    emit({ t: 'mouth', open: 0, v: [1, 0, 0, 0, 0] }, 'overlay');
  }
}

function startCalib() {
  voice.calib = { step: 0, t: 0 };
  emit({ t: 'calib', step: CALIB_STEPS[0][0], left: CALIB_STEPS[0][1], ok: true }, 'panel');
}

function stopCalib() {
  voice.calib = null;
}

function finishCalib() {
  stopCalib();
  if (voice.calibFail) return emit({ t: 'calib', step: 'failed', left: 0, ok: false }, 'panel');
  voice.saved = true;
  emit({ t: 'calib', step: 'done', left: 0, ok: true }, 'panel');
  emit({ t: 'voiceprofile', saved: true }, 'panel');
}

function calibTick() {
  const c = voice.calib;
  if (!c) return;
  if (c.saving) {
    // like the app: no messages while the profile is fitted, then done (or failed)
    c.t += TICK;
    if (c.t >= SAVE_MS) finishCalib();
    return;
  }
  const [step, secs] = CALIB_STEPS[c.step];
  c.t += TICK;
  if (c.t * CALIB_SPEED >= secs * 1000) {
    if (step === 'talk' && voice.weakNext) {
      // too quiet once: the app repeats the step at full length, with ok:false on every message until it passes
      voice.weakNext = false;
      c.weak = true;
      c.t = 0;
      emit({ t: 'calib', step, left: secs, ok: false }, 'panel');
      return;
    }
    if (c.step === CALIB_STEPS.length - 1) {
      c.saving = true;
      c.t = 0;
      return;
    }
    c.step++;
    c.t = 0;
    c.weak = false;
    const next = CALIB_STEPS[c.step];
    emit({ t: 'calib', step: next[0], left: next[1], ok: true }, 'panel');
    return;
  }
  if (c.t % 200 === 0) {
    const left = round2(Math.max(0, secs - (c.t * CALIB_SPEED) / 1000));
    emit({ t: 'calib', step, left, ok: !c.weak }, 'panel');
  }
}

function mouthMsg() {
  const open = round2(0.25 + 0.6 * Math.random());
  const w = [0, 1, 2, 3, 4].map(() => Math.random());
  const sum = w.reduce((a, b) => a + b, 0);
  const v = w.map(x => round2(x / sum));
  v[0] = round2(Math.min(1, Math.max(0, 1 - v.slice(1).reduce((a, b) => a + b, 0))));
  return { t: 'mouth', open, v };
}

// demo: talking, then each mood and laughter in turn; basic mode only has calm and hype
function demoTick() {
  const d = voice.demo;
  const basic = voice.mode === 'basic';
  const allowed = p => (basic ? ['neutral', 'hype'].includes(p.mood) : true)
    && (p.laugh ? !basic && config.voiceAllow.laugh === 1 : true)
    && config.voiceAllow[p.mood] !== 0;
  d.t += TICK;
  if (d.phase < 0 || d.t >= DEMO_PHASES[d.phase].ms) {
    do { d.phase = (d.phase + 1) % DEMO_PHASES.length; } while (!allowed(DEMO_PHASES[d.phase]) && DEMO_PHASES[d.phase].mood !== 'neutral');
    d.t = 0;
    const p = DEMO_PHASES[d.phase];
    d.talk = p.talk;
    voice.mood = p.mood === 'neutral' ? neutral() : { t: 'mood', mood: p.mood, level: p.level, arousal: p.arousal, valence: p.valence };
    emit(voice.mood);
    if (!p.talk) emit({ t: 'mouth', open: 0, v: [1, 0, 0, 0, 0] }, 'overlay');
    if (!basic && !!p.laugh !== voice.laugh) {
      voice.laugh = !!p.laugh;
      emit({ t: 'laugh', on: voice.laugh });
    }
    return;
  }
  const p = DEMO_PHASES[d.phase];
  // a mood is sent again every second while it lasts
  if (p.mood !== 'neutral' && d.t % 1000 === 0) emit(voice.mood);
  if (p.talk && d.t % 100 === 0) emit(mouthMsg(), 'overlay');
}

function command(text) {
  const [name, arg] = text.split(/\s+/);
  const on = arg === 'on';
  if (name === 'fault' && FAULTS.includes(arg)) setFault(arg);
  else if (name === 'mode' && ['model', 'basic'].includes(arg)) voice.mode = arg;
  else if (name === 'refuse' && ['on', 'off'].includes(arg)) voice.refuse = on;
  else if (name === 'weak') voice.weakNext = true;
  else if (name === 'calibfail' && ['on', 'off'].includes(arg)) voice.calibFail = on;
  else if (name === 'drop') for (const s of clients.keys()) s.destroy();
  else if (text) console.error(`unknown command: ${text}`);
}

function send(msg, only) {
  const data = Buffer.from(JSON.stringify(msg));
  const head = data.length < 126 ? Buffer.from([0x81, data.length]) : data.length < 65536
    ? Buffer.from([0x81, 126, data.length >> 8, data.length & 255])
    : Buffer.concat([Buffer.from([0x81, 127]), Buffer.alloc(4), Buffer.from([data.length >>> 24, data.length >>> 16 & 255, data.length >>> 8 & 255, data.length & 255])]);
  only.write(Buffer.concat([head, data]));
}

// audience: 'all', 'panel' or 'overlay', as in the protocol tables
function emit(msg, audience = 'all') {
  for (const [s, role] of clients) if (audience === 'all' || audience === role) send(msg, s);
}

function start() {
  process.stdin.setEncoding('utf8');
  let pendingLine = '';
  process.stdin.on('data', chunk => {
    pendingLine += chunk;
    let i;
    while ((i = pendingLine.indexOf('\n')) >= 0) {
      command(pendingLine.slice(0, i).trim());
      pendingLine = pendingLine.slice(i + 1);
    }
  });
  process.stdin.on('error', () => {});
  // one tick: meter 10 a second, the demo, and calibration at 5 a second
  let clock = 0;
  setInterval(() => {
    clock += TICK;
    if (!voice.on || SOURCE_FAULTS.includes(voice.fault)) return; // a source loss sends no audio at all
    if (clock % 100 === 0) {
      const talking = !!(voice.demo && voice.demo.talk);
      const db = DEMO && talking
        ? round2(-26 + 5 * Math.random())
        : round2(-58 + 14 * (0.5 + 0.5 * Math.sin(clock / 700)));
      emit({ t: 'meter', db, noise: -62, speech: db > config.voiceGate }, 'panel');
    }
    if (voice.demo) demoTick();
    calibTick();
  }, TICK);
  // fake play while a switch is on: W, A+S, D and space blocks, with mouse flicks and clicks
  let n = 0;
  setInterval(() => {
    if (!live.kb && !live.mouse) return;
    n++;
    if (live.mouse) {
      emit({ t: 'move', dx: Math.round(Math.sin(n / 9) * 34), dy: Math.round(Math.cos(n / 13) * 16) }, 'overlay');
      if (n % 37 === 0) emit({ t: 'click', down: true }, 'overlay');
      if (n % 37 === 4) emit({ t: 'click', down: false }, 'overlay');
    }
    if (live.kb) {
      if (n % 20 === 0) emit({ t: 'block', id: [0, 4, 5, 9][(n / 20) % 4], down: true }, 'overlay');
      if (n % 20 === 12) emit({ t: 'block', id: [0, 4, 5, 9][((n - 12) / 20) % 4], down: false }, 'overlay');
    }
  }, 33);
  server.listen(port, '127.0.0.1', () => {
    console.log(`overlay: ${origins[0]}/?stream&token=${token}`);
    console.log(`panel:   ${origins[0]}/panel?token=${token}`);
  });
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) start();
