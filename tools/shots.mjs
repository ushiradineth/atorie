// Deterministic screenshots of overlay/ for regression checks. No dependencies.
//   node tools/shots.mjs <outDir> <spec>...
// A spec is "name|query|js", where query is e.g. "?stream" and js can apply page settings such as
// buddy.apply({scene:'shop'}) before capture. Time and randomness are replaced with a stepped fake
// clock so repeated runs match.
import http from 'node:http';
import { readFile, mkdir, writeFile, mkdtemp, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import os from 'node:os';
import zlib from 'node:zlib';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../overlay');
const chromePath = process.env.CHROME || [
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/Applications/Chromium.app/Contents/MacOS/Chromium',
  '/Applications/Brave Browser.app/Contents/MacOS/Brave Browser',
].find(existsSync);
const types = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.LICENSE': 'text/plain' };

// Runs before any page script. Clock and timers advance only through window.__advance.
const FAKE_CLOCK = `(() => {
  let now = 0, seed = 12345, nextId = 1, raf = [], timers = [];
  performance.now = () => now;
  Math.random = () => { seed |= 0; seed = seed + 0x6D2B79F5 | 0; let t = Math.imul(seed ^ seed >>> 15, 1 | seed);
    t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; };
  window.requestAnimationFrame = cb => { raf.push([nextId, cb]); return nextId++; };
  window.cancelAnimationFrame = id => { raf = raf.filter(r => r[0] !== id); };
  window.setTimeout = (fn, ms = 0) => { const id = nextId++; timers.push({ id, due: now + ms, fn }); return id; };
  window.clearTimeout = id => { timers = timers.filter(t => t.id !== id); };
  window.__errs = [];
  addEventListener('error', e => __errs.push(String(e.message)));
  addEventListener('unhandledrejection', e => __errs.push(String(e.reason?.stack || e.reason)));
  window.__advance = ms => {
    for (let left = ms; left > 0; left -= 16) {
      now += Math.min(16, left);
      const due = timers.filter(t => t.due <= now).sort((a, b) => a.due - b.due);
      timers = timers.filter(t => t.due > now);
      for (const t of due) t.fn();
      const batch = raf; raf = [];
      for (const [, cb] of batch) cb(now);
    }
  };
})();`;

function serve(rootDir = root) {
  return new Promise(resolve => {
    const server = http.createServer(async (req, res) => {
      const { pathname } = new URL(req.url, 'http://127.0.0.1');
      const file = path.resolve(rootDir, '.' + (pathname === '/' ? '/index.html' : decodeURIComponent(pathname)));
      if (!file.startsWith(rootDir + path.sep)) return res.writeHead(403).end();
      let body;
      try { body = await readFile(file); } catch { return res.writeHead(404).end(); }
      res.writeHead(200, { 'content-type': types[path.extname(file)] || 'application/octet-stream' }).end(body);
    });
    server.listen(0, '127.0.0.1', () => resolve(server));
  });
}

export async function navigate({ call, evalJs }, url) {
  // readyState alone can still describe the previous document after Page.navigate returns.
  await evalJs('window.__atorieLeaving = true');
  const response = await call('Page.navigate', { url });
  if (response.result.errorText) throw new Error(`navigation failed: ${response.result.errorText}`);
  for (let i = 0; i < 200; i++) {
    try {
      if (await evalJs('!window.__atorieLeaving && document.readyState === "complete" && !!window.buddy')) return;
    } catch (error) {
      if (!/Execution context was destroyed|Cannot find context/.test(error.message)) throw error;
    }
    await new Promise(resolve => setTimeout(resolve, 25));
  }
  throw new Error(`new character document did not load: ${url}`);
}

export async function runShots(outDir, specs, options = {}) {
  if (!outDir || !specs.length) throw new Error('usage: node tools/shots.mjs <outDir> name|query|js ...');
  if (!chromePath) throw new Error('no Chrome-family browser found; set CHROME to its executable');
  await mkdir(outDir, { recursive: true });
  const server = await serve(options.root);
  const port = server.address().port;
  const profile = await mkdtemp(path.join(os.tmpdir(), 'atorie-shots-'));
  const { width = 1100, height = 760, chromeArgs = [], fakeClock = true } = options;
  const chrome = spawn(chromePath, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`,
    `--window-size=${width},${height}`, '--hide-scrollbars', '--force-device-scale-factor=1',
    process.platform === 'darwin' ? '--use-angle=metal' : '--enable-unsafe-swiftshader', ...chromeArgs, 'about:blank'], { stdio: 'ignore' });
  const failures = [];
  let spawnError;
  chrome.on('error', error => { spawnError = error; });
  try {
    let debugPort;
    let targets;
    for (let i = 0; i < 120 && !targets; i++) {
      await new Promise(r => setTimeout(r, 250));
      if (spawnError) throw new Error(`could not start Chrome: ${spawnError.message}`);
      if (chrome.exitCode !== null || chrome.signalCode !== null) throw new Error(`Chrome exited (${chrome.signalCode || `code ${chrome.exitCode}`})`);
      try {
        const activePort = (await readFile(path.join(profile, 'DevToolsActivePort'), 'utf8')).split('\n')[0];
        debugPort = Number(activePort);
        if (debugPort) targets = (await (await fetch(`http://127.0.0.1:${debugPort}/json`)).json()).filter(t => t.type === 'page');
      } catch {}
    }
    if (!targets?.length) throw new Error('Chrome did not expose a debugging page');
    const ws = new WebSocket(targets[0].webSocketDebuggerUrl);
    await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
    let id = 0; const waiting = new Map(); let pageErrors = [];
    ws.onmessage = e => {
      const m = JSON.parse(e.data);
      if (m.method === 'Runtime.exceptionThrown') pageErrors.push(m.params.exceptionDetails.text || m.params.exceptionDetails.exception?.description || 'uncaught page exception');
      if (m.id && waiting.has(m.id)) { waiting.get(m.id)(m); waiting.delete(m.id); }
    };
    const call = (method, params = {}) => new Promise((resolve, reject) => {
      const n = ++id;
      waiting.set(n, m => m.error ? reject(new Error(m.error.message)) : resolve(m));
      ws.send(JSON.stringify({ id: n, method, params }));
    });
    const evalJs = async expr => {
      const r = await call('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true });
      if (r.result.exceptionDetails || r.result.result?.subtype === 'error') throw new Error(JSON.stringify(r.result.exceptionDetails || r.result.result));
      return r.result.result.value;
    };
    await call('Page.enable');
    await call('Runtime.enable');
    // no external requests: the page must render the same whether or not the network is up
    await call('Network.enable');
    await call('Network.setBlockedURLs', { urls: ['https://fonts.googleapis.com/*', 'https://fonts.gstatic.com/*', 'https://cdnjs.cloudflare.com/*'] });
    await call('Page.addScriptToEvaluateOnNewDocument', { source: (fakeClock ? FAKE_CLOCK : 'window.__errs = [];') + (options.initScript || '') });
    await call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
    await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }] });
    const records = [];
    const session = { call, evalJs, origin: `http://127.0.0.1:${port}` };
    session.navigate = url => navigate(session, url);
    for (const spec of specs) {
      const parsed = typeof spec === 'string' ? (() => { const [name, query, js] = spec.split('|'); return { name, query, js }; })() : spec;
      const { name, query = '', js = '', reuse = false, advance = 1500, after = '', capture = true } = parsed;
      pageErrors = [];
      if (!reuse) {
        // clear saved settings so one shot never inherits another's state
        await call('Storage.clearDataForOrigin', { origin: `http://127.0.0.1:${port}`, storageTypes: 'local_storage' });
        await session.navigate(`http://127.0.0.1:${port}/${query}`);
      }
      // setup runs before the first frame, so it changes the animation from the start
      if (js) await evalJs(js);
      if (fakeClock) await evalJs(`window.__advance(${advance})`);
      const result = after ? await evalJs(after) : undefined;
      const errs = [...pageErrors, ...(await evalJs('window.__errs.join("\\n")')).split('\n').filter(Boolean)];
      records.push({ name, errors: errs, result });
      if (errs.length) failures.push(`${name}: ${errs.join(' | ')}`);
      if (capture) {
        const shot = await call('Page.captureScreenshot', { format: 'png' });
        await writeFile(path.join(outDir, name + '.png'), Buffer.from(shot.result.data, 'base64'));
        console.log('wrote', path.join(outDir, name + '.png'));
      }
    }
    if (options.finish) await options.finish(session, records);
    if (options.summary) await writeFile(options.summary, JSON.stringify(records, null, 2));
    ws.close();
    if (failures.length) throw new Error(`page errors:\n${failures.join('\n')}`);
    return records;
  } finally {
    chrome.kill();
    server.close();
    await new Promise(r => setTimeout(r, 300));
    await rm(profile, { recursive: true, force: true });
  }
}

// Decodes an 8-bit, non-interlaced PNG (what Chrome writes) into raw rows of pixel values.
export function decodePng(buf) {
  if (!buf.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))) throw new Error('not a PNG');
  let p = 8, width, height, depth, colour, interlace, idat = [];
  while (p < buf.length) {
    const length = buf.readUInt32BE(p), type = buf.toString('latin1', p + 4, p + 8), data = buf.subarray(p + 8, p + 8 + length);
    if (type === 'IHDR') { width = data.readUInt32BE(0); height = data.readUInt32BE(4); depth = data[8]; colour = data[9]; interlace = data[12]; }
    if (type === 'IDAT') idat.push(data);
    p += 12 + length;
  }
  const channels = { 0: 1, 2: 3, 4: 2, 6: 4 }[colour];
  if (depth !== 8 || interlace || !channels) throw new Error(`unsupported PNG (depth ${depth}, colour ${colour}, interlace ${interlace})`);
  const raw = zlib.inflateSync(Buffer.concat(idat)), stride = width * channels, out = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)], line = y * (stride + 1) + 1, row = y * stride, above = row - stride;
    for (let x = 0; x < stride; x++) {
      const a = x >= channels ? out[row + x - channels] : 0, b = y ? out[above + x] : 0, c = x >= channels && y ? out[above + x - channels] : 0;
      let predicted = 0;
      if (filter === 1) predicted = a;
      else if (filter === 2) predicted = b;
      else if (filter === 3) predicted = (a + b) >> 1;
      else if (filter === 4) {
        const estimate = a + b - c, pa = Math.abs(estimate - a), pb = Math.abs(estimate - b), pc = Math.abs(estimate - c);
        predicted = pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
      }
      out[row + x] = (raw[line + x] + predicted) & 255;
    }
  }
  return { width, height, channels, pixels: out };
}

// Compares two PNG shots. Identical bytes pass at once. Otherwise every channel of every pixel is compared:
// a pixel differs if any channel does, and its step is the largest channel difference. Three limits apply:
//   maxStep     no channel may differ by more than this
//   maxPixels   at most this many pixels may differ
//   maxCluster  no 4-connected group of differing pixels may be larger than this
// Rendering noise is a few isolated specks, each a step or two off. A real change (a recoloured part or a
// moved edge) is one contiguous area, which the cluster limit catches even when its step and count are small.
export function comparePng(a, b, { maxStep = 8, maxPixels = 200, maxCluster = 16 } = {}) {
  if (a.equals(b)) return { same: true, pixels: 0, largest: 0, cluster: 0, box: null };
  const x = decodePng(a), y = decodePng(b);
  if (x.width !== y.width || x.height !== y.height || x.channels !== y.channels) {
    return { same: false, reason: `size ${x.width}x${x.height}/${x.channels} differs from ${y.width}x${y.height}/${y.channels}` };
  }
  const { width, height } = x;
  const hits = [], steps = new Uint8Array(width * height);
  let largest = 0, left = Infinity, top = Infinity, right = -1, bottom = -1;
  for (let py = 0; py < height; py++) for (let px = 0; px < width; px++) {
    const at = (py * width + px) * x.channels;
    let step = 0;
    for (let c = 0; c < x.channels; c++) step = Math.max(step, Math.abs(x.pixels[at + c] - y.pixels[at + c]));
    if (!step) continue;
    const index = py * width + px;
    hits.push(index); steps[index] = step; largest = Math.max(largest, step);
    left = Math.min(left, px); top = Math.min(top, py); right = Math.max(right, px); bottom = Math.max(bottom, py);
  }
  // largest 4-connected group of differing pixels
  const seen = new Uint8Array(width * height), stack = [];
  let cluster = 0;
  for (const start of hits) {
    if (seen[start]) continue;
    let size = 0;
    seen[start] = 1; stack.push(start);
    while (stack.length) {
      const index = stack.pop(); size++;
      const px = index % width, py = (index - px) / width;
      for (const [nx, ny] of [[px - 1, py], [px + 1, py], [px, py - 1], [px, py + 1]]) {
        if (nx < 0 || ny < 0 || nx >= width || ny >= height) continue;
        const next = ny * width + nx;
        if (steps[next] && !seen[next]) { seen[next] = 1; stack.push(next); }
      }
    }
    cluster = Math.max(cluster, size);
  }
  const pixels = hits.length, box = pixels ? { left, top, right, bottom } : null;
  const same = largest <= maxStep && pixels <= maxPixels && cluster <= maxCluster;
  return { same, pixels, largest, cluster, box, maxStep, maxPixels, maxCluster };
}

export function describeDifference({ pixels, largest, cluster, box, reason, maxStep, maxPixels, maxCluster }) {
  if (reason) return reason;
  const where = box ? `box x ${box.left}-${box.right}, y ${box.top}-${box.bottom}` : 'no box';
  return `${pixels} pixels differ, largest step ${largest} (limit ${maxStep}), largest connected group ${cluster} pixels (limit ${maxCluster}), ${where}; at most ${maxPixels} pixels may differ`;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [outDir, ...specs] = process.argv.slice(2);
  runShots(outDir, specs).catch(e => { console.error(e.message); process.exitCode = 1; });
}
