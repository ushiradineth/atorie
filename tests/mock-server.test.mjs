// Protocol checks for tools/mock-server.mjs: presets over real WebSocket connections and /export
// over real HTTP, with no browser. No fixed sleeps: every wait is for the expected message or response.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { buildExport } from '../tools/mock-server.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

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

function startMock(env = {}) {
  return (async () => {
    const port = await freePort();
    const token = randomBytes(12).toString('hex');
    const childEnv = { ...process.env };
    for (const key of ['PORT', 'TOKEN', 'VOICE', 'TRACKING', 'CALIB_SPEED', 'CALIB_SAVE_MS', 'SCENE', 'AMBIENT', 'SLEEP_AFTER', 'COLORS']) delete childEnv[key];
    Object.assign(childEnv, { PORT: String(port), TOKEN: token }, env);
    const child = spawn(process.execPath, [path.join(repo, 'tools/mock-server.mjs')], { cwd: repo, env: childEnv, stdio: ['pipe', 'pipe', 'pipe'] });
    let out = '';
    child.stdout.on('data', chunk => { out += chunk; });
    child.stderr.on('data', chunk => { out += chunk; });
    const exited = new Promise(resolve => child.on('exit', resolve));
    await new Promise((resolve, reject) => {
      let timer;
      const finish = err => {
        clearTimeout(timer);
        child.stdout.off('data', check);
        child.stderr.off('data', check);
        child.off('exit', onExit);
        if (err) reject(err); else resolve();
      };
      const check = () => { if (out.includes('panel:')) finish(); };
      const onExit = code => finish(new Error(`mock server exited (${code}): ${out}`));
      child.stdout.on('data', check);
      child.stderr.on('data', check);
      child.on('exit', onExit);
      timer = setTimeout(() => finish(new Error(`mock server did not start: ${out}`)), 5000);
      if (child.exitCode !== null) onExit(child.exitCode);
      else check();
    });
    let stopped = false;
    return {
      port,
      token,
      url: `http://127.0.0.1:${port}`,
      stop: async () => {
        if (stopped) return;
        stopped = true;
        child.kill();
        await exited;
      },
    };
  })();
}

async function setup(t, env) {
  const mock = await startMock(env);
  t.after(() => mock.stop());
  return mock;
}

function wsFrame(text) {
  const payload = Buffer.from(text, 'utf8');
  const mask = randomBytes(4);
  let head;
  if (payload.length < 126) head = Buffer.from([0x81, 0x80 | payload.length]);
  else if (payload.length < 65536) {
    head = Buffer.alloc(4);
    head[0] = 0x81;
    head[1] = 0x80 | 126;
    head.writeUInt16BE(payload.length, 2);
  } else {
    head = Buffer.alloc(10);
    head[0] = 0x81;
    head[1] = 0x80 | 127;
    head.writeBigUInt64BE(BigInt(payload.length), 2);
  }
  return Buffer.concat([head, mask, Buffer.from(payload.map((b, i) => b ^ mask[i % 4]))]);
}

// Minimal RFC 6455 client over net so the Origin header can be set the way a page would set it.
function openWs(port, token, role) {
  return new Promise((resolve, reject) => {
    const socket = net.connect(port, '127.0.0.1');
    const key = randomBytes(16).toString('base64');
    const request = [
      `GET /ws?token=${encodeURIComponent(token)}&role=${encodeURIComponent(role)} HTTP/1.1`,
      `Host: 127.0.0.1:${port}`,
      'Upgrade: websocket',
      'Connection: Upgrade',
      `Sec-WebSocket-Key: ${key}`,
      'Sec-WebSocket-Version: 13',
      `Origin: http://127.0.0.1:${port}`,
      '',
      '',
    ].join('\r\n');
    const messages = [];
    const pending = new Set();
    let cursor = 0;
    let buf = Buffer.alloc(0);
    let handshakeDone = false;
    let closed = false;
    const closeWaiters = [];

    const waitFor = (label, pred, ms = 4000) => new Promise((res, rej) => {
      let timer;
      const entry = {
        check() {
          for (let i = cursor; i < messages.length; i++) {
            if (!pred(messages[i])) continue;
            const msg = messages[i];
            const skipped = messages.slice(cursor, i);
            cursor = i + 1;
            finish();
            res({ msg, skipped });
            return true;
          }
          return false;
        },
        fail(err) {
          finish();
          rej(err);
        },
      };
      const finish = () => {
        clearTimeout(timer);
        pending.delete(entry);
      };
      pending.add(entry);
      timer = setTimeout(() => entry.fail(new Error(`timed out waiting for ${label}; unread: ${JSON.stringify(messages.slice(cursor))}`)), ms);
      if (entry.check()) return;
    });

    const parseFrames = () => {
      for (;;) {
        if (buf.length < 2) return;
        const opcode = buf[0] & 15;
        const masked = buf[1] & 128;
        let len = buf[1] & 127;
        let off = 2;
        if (len === 126) {
          if (buf.length < 4) return;
          len = buf.readUInt16BE(2);
          off = 4;
        } else if (len === 127) {
          if (buf.length < 10) return;
          len = Number(buf.readBigUInt64BE(2));
          off = 10;
        }
        const start = off + (masked ? 4 : 0);
        if (buf.length < start + len) return;
        let payload = buf.subarray(start, start + len);
        if (masked) {
          const m = buf.subarray(off, off + 4);
          payload = Buffer.from(payload.map((b, i) => b ^ m[i % 4]));
        }
        buf = buf.subarray(start + len);
        if (opcode === 8) {
          socket.end();
          return;
        }
        if (opcode === 1) {
          messages.push(JSON.parse(payload.toString('utf8')));
          for (const entry of [...pending]) entry.check();
        }
      }
    };

    const client = {
      messages,
      waitFor,
      send(msg) { socket.write(wsFrame(JSON.stringify(msg))); },
      close() {
        return new Promise(resolve => {
          if (closed || socket.destroyed) return resolve();
          closeWaiters.push(resolve);
          // a masked empty close frame, then FIN: the server closes when it sees the close frame
          socket.write(Buffer.from([0x88, 0x80, ...randomBytes(4)]));
          socket.end();
        });
      },
    };

    socket.on('connect', () => socket.write(request));
    socket.on('data', chunk => {
      buf = Buffer.concat([buf, chunk]);
      if (!handshakeDone) {
        const end = buf.indexOf('\r\n\r\n');
        if (end < 0) return;
        const head = buf.subarray(0, end).toString('latin1');
        if (!head.startsWith('HTTP/1.1 101')) {
          reject(new Error(`websocket handshake failed: ${head}`));
          socket.destroy();
          return;
        }
        handshakeDone = true;
        buf = buf.subarray(end + 4);
        parseFrames();
        resolve(client);
        return;
      }
      parseFrames();
    });
    socket.on('error', err => {
      if (!handshakeDone) reject(err);
      for (const entry of [...pending]) entry.fail(err);
    });
    socket.on('close', () => {
      closed = true;
      for (const resolveClose of closeWaiters.splice(0)) resolveClose();
      for (const entry of [...pending]) entry.fail(new Error('socket closed'));
    });
  });
}

async function openPanel(t, mock) {
  const c = await openWs(mock.port, mock.token, 'panel');
  t.after(() => c.close());
  const { msg: presets, skipped } = await c.waitFor('panel snapshot presets', m => m.t === 'presets');
  await c.waitFor('panel snapshot end', m => m.t === 'voiceprofile');
  return { c, names: presets.names, config: skipped.find(m => m.t === 'config') };
}

async function openOverlay(t, mock) {
  const c = await openWs(mock.port, mock.token, 'overlay');
  t.after(() => c.close());
  await c.waitFor('overlay snapshot state', m => m.t === 'state');
  return c;
}

const waitConfig = async (c, pred = () => true, label = 'config') => {
  const { msg } = await c.waitFor(label, m => m.t === 'config' && pred(m));
  return msg;
};
const waitPresets = async (c, pred = () => true, label = 'presets') => {
  const { msg } = await c.waitFor(label, m => m.t === 'presets' && pred(m.names));
  return msg.names;
};
const waitError = async (c, message) => {
  const { msg } = await c.waitFor(`error ${JSON.stringify(message)}`, m => m.t === 'error' && m.message === message);
  return msg;
};
const configOf = ({ t, ...rest }) => rest;

test('save broadcasts sorted preset names to every panel, not overlays, and later panels get them', async t => {
  const mock = await setup(t);
  const a = await openPanel(t, mock);
  const b = await openPanel(t, mock);
  const overlay = await openOverlay(t, mock);
  assert.deepEqual(a.names, []);
  assert.deepEqual(b.names, []);

  a.c.send({ t: 'set', patch: { wear: 'beanie', mood: 'happy', slant: 7, colors: { skin: '#112233' }, show: { cat: 0 }, voiceGate: -40 } });
  await waitConfig(a.c, m => m.wear === 'beanie');
  await waitConfig(b.c, m => m.wear === 'beanie');
  await waitConfig(overlay, m => m.wear === 'beanie', 'overlay config');

  a.c.send({ t: 'preset', op: 'save', name: 'zeta' });
  assert.deepEqual(await waitPresets(a.c, n => n.includes('zeta')), ['zeta']);
  assert.deepEqual(await waitPresets(b.c, n => n.includes('zeta')), ['zeta']);
  // a broadcast after the save shows whether anything leaked to the overlay, in order
  a.c.send({ t: 'set', patch: { slant: 8 } });
  await waitConfig(overlay, m => m.slant === 8, 'overlay sentinel config');
  assert.equal(overlay.messages.some(m => m.t === 'presets'), false, 'presets reached an overlay');

  // saving the same name replaces the stored copy
  a.c.send({ t: 'set', patch: { wear: 'hoodie' } });
  await waitConfig(a.c, m => m.wear === 'hoodie');
  await waitConfig(overlay, m => m.wear === 'hoodie', 'overlay config after set');
  a.c.send({ t: 'preset', op: 'save', name: 'zeta' });
  assert.deepEqual(await waitPresets(a.c, n => n.length === 1 && n[0] === 'zeta', 'presets after replace'), ['zeta']);
  assert.deepEqual(await waitPresets(b.c, n => n.length === 1 && n[0] === 'zeta', 'panel presets after replace'), ['zeta']);
  a.c.send({ t: 'preset', op: 'load', name: 'zeta' });
  assert.equal((await waitConfig(a.c, m => m.wear === 'hoodie')).wear, 'hoodie', 'load did not bring back the replaced copy');

  // Rust's BTreeMap<String> order is UTF-8 byte order; JS default sort is UTF-16
  const names = ['beta', 'Alpha', 'é', '\uFFFD', '😀'];
  for (const name of names) {
    a.c.send({ t: 'preset', op: 'save', name });
    await waitPresets(a.c, list => list.includes(name), `panel A presets with ${name}`);
    await waitPresets(b.c, list => list.includes(name), `panel B presets with ${name}`);
  }
  const sorted = ['Alpha', 'beta', 'zeta', 'é', '\uFFFD', '😀'];
  assert.deepEqual(b.c.messages.filter(m => m.t === 'presets').at(-1).names, sorted);
  const c = await openPanel(t, mock);
  assert.deepEqual(c.names, sorted);
});

test('presets stay in memory only and are gone when the mock stops', async t => {
  const first = await setup(t);
  const panel = await openPanel(t, first);
  panel.c.send({ t: 'preset', op: 'save', name: 'kept' });
  assert.deepEqual(await waitPresets(panel.c, n => n.includes('kept')), ['kept']);
  await first.stop();
  const second = await setup(t);
  const fresh = await openPanel(t, second);
  assert.deepEqual(fresh.names, []);
});

test('save checks preset names by characters and sends errors only to the sender', async t => {
  const mock = await setup(t);
  const a = await openPanel(t, mock);
  const b = await openPanel(t, mock);
  const overlay = await openOverlay(t, mock);

  a.c.send({ t: 'preset', op: 'save', name: '' });
  await waitError(a.c, 'preset names must be 1 to 40 characters');
  a.c.send({ t: 'preset', op: 'save', name: 'a'.repeat(41) });
  await waitError(a.c, 'preset names must be 1 to 40 characters');

  a.c.send({ t: 'set', patch: { slant: 12 } });
  await waitConfig(a.c, m => m.slant === 12);
  await waitConfig(b.c, m => m.slant === 12);
  await waitConfig(overlay, m => m.slant === 12, 'overlay sentinel config');
  assert.equal(b.c.messages.some(m => m.t === 'error'), false, 'save error reached another panel');
  assert.equal(overlay.messages.some(m => m.t === 'error'), false, 'save error reached an overlay');
  assert.equal(a.c.messages.filter(m => m.t === 'presets').length, 1, 'an invalid name was stored');
  assert.deepEqual((await openPanel(t, mock)).names, []);

  // Rust counts chars(), so 40 astral emoji are 40 characters, not 80 UTF-16 units
  const c = await openPanel(t, mock);
  const emoji = '😀'.repeat(40);
  a.c.send({ t: 'preset', op: 'save', name: emoji });
  assert.deepEqual(await waitPresets(a.c, n => n.includes(emoji)), [emoji]);
  assert.deepEqual(await waitPresets(b.c, n => n.includes(emoji)), [emoji]);
  assert.deepEqual(await waitPresets(c.c, n => n.includes(emoji), 'third panel presets'), [emoji]);
});

test('load and delete match the app, including full copies and unknown names', async t => {
  const mock = await setup(t);
  const a = await openPanel(t, mock);
  const b = await openPanel(t, mock);
  const overlay = await openOverlay(t, mock);

  a.c.send({ t: 'set', patch: { wear: 'beanie', mood: 'happy', slant: 4, colors: { skin: '#112233' }, show: { cat: 0 }, voiceGate: -42 } });
  const saved = configOf(await waitConfig(a.c, m => m.wear === 'beanie'));
  await waitConfig(b.c, m => m.wear === 'beanie');
  await waitConfig(overlay, m => m.wear === 'beanie', 'overlay config');
  a.c.send({ t: 'preset', op: 'save', name: 'day' });
  await waitPresets(a.c, n => n.includes('day'));
  await waitPresets(b.c, n => n.includes('day'));

  // changing settings after a save does not change the saved copy
  a.c.send({ t: 'set', patch: { wear: 'aviator', mood: 'angry', slant: -5, colors: { skin: '#abcdef' }, show: { cat: 1 }, voiceGate: -30 } });
  await waitConfig(a.c, m => m.wear === 'aviator');
  await waitConfig(b.c, m => m.wear === 'aviator');
  await waitConfig(overlay, m => m.wear === 'aviator', 'overlay config after change');

  a.c.send({ t: 'preset', op: 'load', name: 'day' });
  assert.deepEqual(configOf(await waitConfig(a.c, m => m.wear === 'beanie')), saved);
  assert.deepEqual(configOf(await waitConfig(b.c, m => m.wear === 'beanie')), saved);
  assert.deepEqual(configOf(await waitConfig(overlay, m => m.wear === 'beanie', 'overlay load config')), saved);

  // changing settings after a load does not change the saved copy either
  a.c.send({ t: 'set', patch: { wear: 'hoodie', colors: { skin: null } } });
  await waitConfig(a.c, m => m.wear === 'hoodie');
  await waitConfig(b.c, m => m.wear === 'hoodie');
  await waitConfig(overlay, m => m.wear === 'hoodie', 'overlay config after post-load change');
  a.c.send({ t: 'preset', op: 'load', name: 'day' });
  assert.deepEqual(configOf(await waitConfig(a.c, m => m.wear === 'beanie')), saved);
  assert.deepEqual(configOf(await waitConfig(b.c, m => m.wear === 'beanie')), saved);
  assert.deepEqual(configOf(await waitConfig(overlay, m => m.wear === 'beanie', 'overlay second load config')), saved);

  // unknown load: error to sender only, config unchanged
  a.c.send({ t: 'preset', op: 'load', name: 'nope' });
  await waitError(a.c, 'there is no preset called nope');
  a.c.send({ t: 'set', patch: { slant: 6 } });
  const changed = configOf(await waitConfig(a.c, m => m.slant === 6));
  assert.deepEqual(changed, { ...saved, slant: 6 });
  await waitConfig(b.c, m => m.slant === 6);
  await waitConfig(overlay, m => m.slant === 6, 'overlay sentinel config');
  assert.equal(b.c.messages.some(m => m.t === 'error'), false, 'unknown load error reached another panel');
  assert.equal(overlay.messages.some(m => m.t === 'error'), false, 'unknown load error reached an overlay');

  // unknown delete: error to sender only, names unchanged
  a.c.send({ t: 'preset', op: 'delete', name: 'nope' });
  await waitError(a.c, 'there is no preset called nope');
  a.c.send({ t: 'set', patch: { slant: 8 } });
  await waitConfig(a.c, m => m.slant === 8);
  await waitConfig(b.c, m => m.slant === 8);
  await waitConfig(overlay, m => m.slant === 8, 'overlay sentinel config');
  assert.equal(b.c.messages.some(m => m.t === 'error'), false, 'unknown delete error reached another panel');
  assert.equal(overlay.messages.some(m => m.t === 'error'), false, 'unknown delete error reached an overlay');
  assert.deepEqual((await openPanel(t, mock)).names, ['day']);

  // delete known: removed, presets goes to every panel and not overlays
  a.c.send({ t: 'preset', op: 'delete', name: 'day' });
  assert.deepEqual(await waitPresets(a.c), []);
  assert.deepEqual(await waitPresets(b.c), []);
  a.c.send({ t: 'set', patch: { slant: 9 } });
  await waitConfig(overlay, m => m.slant === 9, 'overlay sentinel after delete');
  assert.equal(overlay.messages.some(m => m.t === 'presets'), false, 'presets delete reached an overlay');
  assert.deepEqual((await openPanel(t, mock)).names, []);
  a.c.send({ t: 'preset', op: 'load', name: 'day' });
  await waitError(a.c, 'there is no preset called day');
});

test('names __proto__ and constructor work like any other preset', async t => {
  const mock = await setup(t);
  const a = await openPanel(t, mock);
  a.c.send({ t: 'set', patch: { wear: 'lantern' } });
  await waitConfig(a.c, m => m.wear === 'lantern');
  a.c.send({ t: 'preset', op: 'save', name: '__proto__' });
  assert.deepEqual(await waitPresets(a.c, n => n.includes('__proto__')), ['__proto__']);
  a.c.send({ t: 'set', patch: { wear: 'catcap' } });
  await waitConfig(a.c, m => m.wear === 'catcap');
  a.c.send({ t: 'preset', op: 'save', name: 'constructor' });
  assert.deepEqual(await waitPresets(a.c, n => n.includes('constructor')), ['__proto__', 'constructor']);
  a.c.send({ t: 'set', patch: { wear: 'hoodie' } });
  await waitConfig(a.c, m => m.wear === 'hoodie');
  a.c.send({ t: 'preset', op: 'load', name: '__proto__' });
  assert.equal((await waitConfig(a.c, m => m.wear === 'lantern')).wear, 'lantern');
  a.c.send({ t: 'preset', op: 'load', name: 'constructor' });
  assert.equal((await waitConfig(a.c, m => m.wear === 'catcap')).wear, 'catcap');
  a.c.send({ t: 'preset', op: 'delete', name: '__proto__' });
  assert.deepEqual(await waitPresets(a.c, n => !n.includes('__proto__')), ['constructor']);
  a.c.send({ t: 'preset', op: 'delete', name: 'constructor' });
  assert.deepEqual(await waitPresets(a.c, n => n.length === 0), []);
});

test('unknown op, missing or non-text name and extra fields are unrecognised to the sender only', async t => {
  const mock = await setup(t);
  const a = await openPanel(t, mock);
  const b = await openPanel(t, mock);
  const overlay = await openOverlay(t, mock);
  const bad = [
    { t: 'preset', op: 'rename', name: 'day' },
    { t: 'preset', name: 'day' },
    { t: 'preset', op: 'save' },
    { t: 'preset', op: 'save', name: 123 },
    { t: 'preset', op: 'save', name: null },
    { t: 'preset', op: 'load', name: ['day'] },
    { t: 'preset', op: 'delete', name: { name: 'day' } },
    { t: 'preset', op: 'save', name: 'day', extra: true },
    { t: 'preset', op: 'load', name: 'day', extra: false },
  ];
  for (const msg of bad) {
    a.c.send(msg);
    await waitError(a.c, 'unrecognised message');
  }
  a.c.send({ t: 'set', patch: { slant: 20 } });
  await waitConfig(a.c, m => m.slant === 20);
  await waitConfig(b.c, m => m.slant === 20);
  await waitConfig(overlay, m => m.slant === 20, 'overlay sentinel config');
  assert.equal(b.c.messages.some(m => m.t === 'error'), false, 'malformed preset error reached another panel');
  assert.equal(overlay.messages.some(m => m.t === 'error'), false, 'malformed preset error reached an overlay');
  assert.equal(a.c.messages.filter(m => m.t === 'presets').length, 1, 'a malformed preset message stored something');
  const fresh = await openPanel(t, mock);
  assert.deepEqual(fresh.names, []);
  assert.equal(fresh.config.slant, 20);
});

test('any preset message from an overlay is ignored with no reply', async t => {
  const mock = await setup(t);
  const a = await openPanel(t, mock);
  const overlay = await openOverlay(t, mock);
  a.c.send({ t: 'set', patch: { wear: 'hoodie' } });
  await waitConfig(a.c, m => m.wear === 'hoodie');
  await waitConfig(overlay, m => m.wear === 'hoodie', 'overlay config hoodie');
  a.c.send({ t: 'preset', op: 'save', name: 'day' });
  await waitPresets(a.c, n => n.includes('day'));
  a.c.send({ t: 'set', patch: { wear: 'beanie' } });
  await waitConfig(a.c, m => m.wear === 'beanie');
  await waitConfig(overlay, m => m.wear === 'beanie', 'overlay config beanie');
  const before = overlay.messages.length;

  // Send frames then FIN on the same connection: the server processes the frames before the
  // socket closes, and any reply written before closing would be read before the close event.
  overlay.send({ t: 'preset', op: 'save', name: 'from-overlay' });
  overlay.send({ t: 'preset', op: 'load', name: 'day' });
  overlay.send({ t: 'preset', op: 'delete', name: 'day' });
  overlay.send({ t: 'preset', op: 'bogus', name: 'day' });
  await overlay.close();
  assert.equal(overlay.messages.length, before, 'an overlay got a reply to a preset message');

  const fresh = await openPanel(t, mock);
  assert.deepEqual(fresh.names, ['day']);
  assert.equal(fresh.config.wear, 'beanie');
});

test('GET /export needs the token and serves the built page with the current config', async t => {
  const color = '</script><b>';
  const mock = await setup(t, { COLORS: JSON.stringify({ skin: color }) });

  for (const query of ['', '?token=wrong']) {
    const res = await fetch(`${mock.url}/export${query}`);
    assert.equal(res.status, 403);
    const body = await res.text();
    assert.equal(body, '');
    assert.equal(body.includes('ATORIE_EXPORT'), false);
    assert.equal(body.includes(color), false);
  }

  const res = await fetch(`${mock.url}/export?token=${encodeURIComponent(mock.token)}`);
  assert.equal(res.status, 200);
  assert.equal(res.headers.get('content-type'), 'text/html; charset=utf-8');
  assert.equal(res.headers.get('content-disposition'), 'attachment; filename="atorie.html"');
  const body = await res.text();
  const [page, options, three] = await Promise.all([
    readFile(path.join(repo, 'overlay/index.html'), 'utf8'),
    readFile(path.join(repo, 'overlay/options.js'), 'utf8'),
    readFile(path.join(repo, 'overlay/vendor/three.min.js'), 'utf8'),
  ]);
  assert.equal(body.includes('fonts.googleapis.com'), false, 'font link was not removed');
  assert.equal(body.includes('<link href="https://fonts.googleapis.com'), false, 'font link was not removed');
  assert.equal(body.includes('<script src="options.js"></script>'), false, 'options tag was not inlined');
  assert.equal(body.includes('<script src="vendor/three.min.js"></script>'), false, 'three tag was not inlined');
  assert.ok(body.includes(`<script>${options}</script>`), 'options.js was not inlined byte for byte');
  assert.ok(body.includes(`<script>${three}</script>`), 'three.js was not inlined byte for byte');
  assert.ok(page.includes('const T=window.THREE,$=i=>document.getElementById(i)'), 'expected the real overlay page');

  const marker = 'window.ATORIE_EXPORT=';
  const start = body.indexOf(marker) + marker.length;
  const end = body.indexOf(';</script>\n<script>', start);
  assert.ok(start >= marker.length && end > start, 'config script missing');
  const rawJson = body.slice(start, end);
  assert.ok(start < body.indexOf('const T=window.THREE'), 'config must come before the main script');
  assert.equal(rawJson.includes('<'), false, 'angle bracket was not escaped in the config');
  assert.ok(rawJson.includes('\\u003c/script>\\u003cb'));
  assert.deepEqual(JSON.parse(rawJson), {
    voiceMouth: 1, voiceGate: -50, voiceMood: 1, voiceSense: 1, voiceHold: 4,
    voiceAllow: { angry: 1, happy: 1, hype: 1, laugh: 1, sad: 1, surprised: 1 },
    wear: 'shu', mood: 'auto', scene: 'over', slant: 11,
    show: { cat: 1, coffee: 0, kb: 1, lamp: 0, mouse: 1, table: 0 },
    ambient: 'rest', sleepAfter: 0, sensitivity: 1,
    colors: { skin: color },
  });
  assert.equal(rawJson, '{"voiceMouth":1.0,"voiceGate":-50.0,"voiceMood":1,"voiceSense":1.0,"voiceHold":4.0,"voiceAllow":{"angry":1,"happy":1,"hype":1,"laugh":1,"sad":1,"surprised":1},"wear":"shu","mood":"auto","scene":"over","slant":11.0,"show":{"cat":1,"coffee":0,"kb":1,"lamp":0,"mouse":1,"table":0},"ambient":"rest","sleepAfter":0,"sensitivity":1.0,"colors":{"skin":"\\u003c/script>\\u003cb>"}}');

  const panel = await openPanel(t, mock);
  panel.c.send({ t: 'set', patch: { wear: 'hoodie', slant: 3 } });
  await waitConfig(panel.c, m => m.wear === 'hoodie');
  const changed = await (await fetch(`${mock.url}/export?token=${encodeURIComponent(mock.token)}`)).text();
  const changedStart = changed.indexOf(marker) + marker.length;
  const changedEnd = changed.indexOf(';</script>\n<script>', changedStart);
  const changedJson = JSON.parse(changed.slice(changedStart, changedEnd));
  assert.equal(changedJson.wear, 'hoodie');
  assert.equal(changedJson.slant, 3);
  assert.ok(changed.slice(changedStart, changedEnd).includes('"slant":3.0'));
});

test('export build refuses missing or duplicate tags and script end tags, and keeps $ patterns', async () => {
  const [page, options, three] = await Promise.all([
    readFile(path.join(repo, 'overlay/index.html'), 'utf8'),
    readFile(path.join(repo, 'overlay/options.js'), 'utf8'),
    readFile(path.join(repo, 'overlay/vendor/three.min.js'), 'utf8'),
  ]);
  const config = {
    voiceMouth: 1, voiceGate: -50, voiceMood: 1, voiceSense: 1, voiceHold: 4,
    voiceAllow: { happy: 1, hype: 1, angry: 1, sad: 1, surprised: 1, laugh: 1 },
    wear: 'shu', mood: 'auto', scene: 'over', slant: 11,
    show: { cat: 1, coffee: 0, lamp: 0, table: 0, mouse: 1, kb: 1 },
    ambient: 'rest', sleepAfter: 0, sensitivity: 1, colors: {},
  };
  const FONT_LINK = '<link href="https://fonts.googleapis.com/css2?family=Grandstander:wght@500;700&display=swap" rel="stylesheet">';
  const OPTIONS_TAG = '<script src="options.js"></script>';
  const THREE_TAG = '<script src="vendor/three.min.js"></script>';
  const MAIN_TAG = '<script>';

  const brokenPages = [
    page.replace(FONT_LINK, ''),
    page.replace(FONT_LINK, FONT_LINK + FONT_LINK),
    page.replace(MAIN_TAG, ''),
    page.replace(MAIN_TAG, MAIN_TAG + MAIN_TAG),
    page.replace(OPTIONS_TAG, ''),
    page.replace(OPTIONS_TAG, OPTIONS_TAG + OPTIONS_TAG),
    page.replace(THREE_TAG, ''),
    page.replace(THREE_TAG, THREE_TAG + THREE_TAG),
  ];
  for (const broken of brokenPages) {
    assert.throws(() => buildExport(broken, options, three, config), /expected exactly one/);
  }
  assert.throws(() => buildExport(page, 'var x = "</script>";', three, config), /cannot be inlined/);
  assert.throws(() => buildExport(page, 'var x = "</ScRiPt>";', three, config), /cannot be inlined/);
  assert.throws(() => buildExport(page, options, 'var x = "</script>";', config), /cannot be inlined/);

  // $& and friends must arrive as text, not as String.replace replacement patterns
  const tricky = ['$&', "$'", '$`', '$$', '$1', '$<name>'].join('|');
  const optionsTricky = `var opts=${JSON.stringify(tricky)};`;
  const threeTricky = `var lib=${JSON.stringify(tricky)};`;
  const out = buildExport(page, optionsTricky, threeTricky, config);
  assert.ok(out.includes(`<script>${optionsTricky}</script>`), 'options code was changed by replacement patterns');
  assert.ok(out.includes(`<script>${threeTricky}</script>`), 'three code was changed by replacement patterns');
});
