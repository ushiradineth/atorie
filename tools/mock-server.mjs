// Stand-in for the desktop app: serves the overlay and panel, relays settings, sends fake input.
// No dependencies.
//   node tools/mock-server.mjs     then open the printed URLs (the overlay URL is the OBS Browser Source)
//
// Env:
//   TRACKING=0    no fake input at all; `track` is refused, so the switches stay off (the app with tracking unavailable)
//   TRACKING=on   both switches start on (the old demo). Default: off, as in the app at every launch
//   SCENE, AMBIENT, SLEEP_AFTER, COLORS (JSON)   starting values
//
// Protocol: docs/SPEC.md and .agents/plans/mope-v1.md. Validation mirrors app/mope/src/config.rs.
// Not here: presets and /export (only the real app has them; the panel gets an error for them).
import http from 'node:http';
import { createHash, randomBytes } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../overlay');
const port = Number(process.env.PORT || 4747);
const token = process.env.TOKEN || randomBytes(12).toString('hex');
const origins = [`http://127.0.0.1:${port}`, `http://localhost:${port}`];
const types = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.LICENSE': 'text/plain' };
const TRACKING_DISABLED = process.env.TRACKING === '0';
const MAX_MESSAGE = 16 * 1024;
const clients = new Map(); // socket -> 'overlay' | 'panel'

const ENUMS = {
  wear: ['shu', 'none', 'hoodie', 'beanie', 'nightcap', 'headset', 'aviator', 'catcap', 'lantern'],
  mood: ['auto', 'sad', 'hype', 'sleep'],
  scene: ['over', 'shop', 'room', 'clean'],
  ambient: ['rest', 'pretend'],
};
const PROPS = ['cat', 'coffee', 'lamp', 'table', 'mouse', 'kb'];
let config = {
  wear: 'shu', mood: 'auto', scene: process.env.SCENE || 'over', slant: 11,
  show: { cat: 1, coffee: 0, lamp: 0, table: 0, mouse: 1, kb: 1 },
  ambient: process.env.AMBIENT || 'rest', sleepAfter: Number(process.env.SLEEP_AFTER || 0), sensitivity: 1,
  colors: JSON.parse(process.env.COLORS || '{}'),
};
let live = { kb: process.env.TRACKING === 'on', mouse: process.env.TRACKING === 'on' };

const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, origins[0]);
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
  send(configMsg(), socket);
  send({ t: 'state', ...live }, socket);
  if (role === 'panel') send({ t: 'presets', names: [] }, socket);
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

function onMessage(socket, role, text) {
  if (role !== 'panel') return; // overlay sockets are read only
  let m;
  try { m = JSON.parse(text); } catch { return send({ t: 'error', message: 'unrecognised message' }, socket); }
  if (m.t === 'set') {
    if (!m.patch || typeof m.patch !== 'object' || Array.isArray(m.patch)) return send({ t: 'error', message: 'patch must be an object' }, socket);
    const err = applyPatch(m.patch);
    if (err) return send({ t: 'error', message: err }, socket);
    send(configMsg());
  } else if (m.t === 'track') {
    if (TRACKING_DISABLED) return send({ t: 'error', message: 'tracking is off in the mock (TRACKING=0)' }, socket);
    live = { kb: !!m.kb, mouse: !!m.mouse };
    send({ t: 'state', ...live });
    send({ t: 'release' }); // switching clears held keys, as the app does
  } else if (m.t === 'preset') {
    send({ t: 'error', message: 'presets are only in the real app' }, socket);
  } else {
    send({ t: 'error', message: 'unrecognised message' }, socket);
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

const configMsg = () => ({ t: 'config', ...config });

function send(msg, only) {
  const data = Buffer.from(JSON.stringify(msg));
  const head = data.length < 126 ? Buffer.from([0x81, data.length]) : data.length < 65536
    ? Buffer.from([0x81, 126, data.length >> 8, data.length & 255])
    : Buffer.concat([Buffer.from([0x81, 127]), Buffer.alloc(4), Buffer.from([data.length >>> 24, data.length >>> 16 & 255, data.length >>> 8 & 255, data.length & 255])]);
  for (const s of only ? [only] : clients.keys()) s.write(Buffer.concat([head, data]));
}

// fake play while a switch is on: W, A+S, D and space blocks, with mouse flicks and clicks
let n = 0;
setInterval(() => {
  if (!live.kb && !live.mouse) return;
  n++;
  if (live.mouse) {
    send({ t: 'move', dx: Math.round(Math.sin(n / 9) * 34), dy: Math.round(Math.cos(n / 13) * 16) });
    if (n % 37 === 0) send({ t: 'click', down: true });
    if (n % 37 === 4) send({ t: 'click', down: false });
  }
  if (live.kb) {
    if (n % 20 === 0) send({ t: 'block', id: [0, 4, 5, 9][(n / 20) % 4], down: true });
    if (n % 20 === 12) send({ t: 'block', id: [0, 4, 5, 9][((n - 12) / 20) % 4], down: false });
  }
}, 33);

server.listen(port, '127.0.0.1', () => {
  console.log(`overlay: ${origins[0]}/?stream&token=${token}`);
  console.log(`panel:   ${origins[0]}/panel?token=${token}`);
});
