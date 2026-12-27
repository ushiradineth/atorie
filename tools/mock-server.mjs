// Stand-in for the desktop app: serves the overlay and sends fake input. No dependencies.
//   node tools/mock-server.mjs     then open the printed URL (or add it as an OBS Browser Source)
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
const clients = new Set();

const server = http.createServer(async (req, res) => {
  const { pathname } = new URL(req.url, origins[0]);
  const file = path.resolve(root, '.' + (pathname === '/' ? '/index.html' : decodeURIComponent(pathname)));
  if (!file.startsWith(root + path.sep)) return res.writeHead(403).end();
  try { const body = await readFile(file); res.writeHead(200, { 'content-type': types[path.extname(file)] || 'application/octet-stream' }).end(body); }
  catch { res.writeHead(404).end(); }
});

server.on('upgrade', (req, socket) => {
  const url = new URL(req.url, origins[0]);
  // both checks matter: any website can try to open a socket to localhost
  if (url.pathname !== '/ws' || url.searchParams.get('token') !== token || !origins.includes(req.headers.origin)) return socket.end('HTTP/1.1 403 Forbidden\r\n\r\n');
  const accept = createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
  socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
  clients.add(socket);
  socket.on('close', () => clients.delete(socket)).on('error', () => clients.delete(socket)).resume();
  send({ t: 'config', wear: 'shu', mood: 'auto', scene: process.env.SCENE || 'over', slant: 11,
    show: { cat: 1, coffee: 0, lamp: 0, table: 0, mouse: 1, kb: 1 },
    ambient: process.env.AMBIENT || 'rest', sleepAfter: Number(process.env.SLEEP_AFTER || 0), sensitivity: 1,
    colors: JSON.parse(process.env.COLORS || '{}') }, socket);
  send({ t: 'state', kb: TRACKING, mouse: TRACKING }, socket);
});

function send(msg, only) {
  const data = Buffer.from(JSON.stringify(msg));
  const head = data.length < 126 ? Buffer.from([0x81, data.length]) : Buffer.from([0x81, 126, data.length >> 8, data.length & 255]);
  for (const s of only ? [only] : clients) s.write(Buffer.concat([head, data]));
}

// TRACKING=0 sends no fake input and reports both switches off, like the app with tracking disabled
const TRACKING = process.env.TRACKING !== '0';
// fake play: W, A+S, D and space blocks, with mouse flicks and clicks
let n = 0;
if (TRACKING) setInterval(() => {
  n++;
  send({ t: 'move', dx: Math.round(Math.sin(n / 9) * 34), dy: Math.round(Math.cos(n / 13) * 16) });
  if (n % 20 === 0) send({ t: 'block', id: [0, 4, 5, 9][(n / 20) % 4], down: true });
  if (n % 20 === 12) send({ t: 'block', id: [0, 4, 5, 9][((n - 12) / 20) % 4], down: false });
  if (n % 37 === 0) send({ t: 'click', down: true });
  if (n % 37 === 4) send({ t: 'click', down: false });
}, 33);

server.listen(port, '127.0.0.1', () => console.log(`${origins[0]}/?stream&token=${token}`));
