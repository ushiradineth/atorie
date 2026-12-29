// What one frame of the OBS overlay costs. No dependencies.
//   node tools/cost.mjs [--size 1100x760] [--swiftshader] [--live] [--matrix] [--level n] [--frames n] [--json]
//     [--root <overlay dir>]        (--level fixes the automatic quality level, 0 to 6)
// Draw calls and triangles are counted on the WebGL context of `#stage canvas`, shadow pass included.
// The clock is stepped 16 ms at a time, so every run draws the same frames. `main ms` is the average time the
// page's own code takes to run one frame (the browser's timer only ticks in 0.1 ms). `frame ms` also waits for
// the pixels, so it includes drawing them (with --swiftshader, on the CPU). `--live` also runs on the real clock and reports frames a second.
// `--matrix` draws every outfit in every scene and reports the most expensive frame.
import { mkdtemp, rm, readFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';
import { runShots } from './shots.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

// Counts every draw on the overlay's canvas. Installed before the page makes its context.
const COUNTER = `(() => {
  window.__gl = { calls: 0, triangles: 0, context: null };
  for (const type of [window.WebGLRenderingContext, window.WebGL2RenderingContext]) {
    if (!type) continue;
    for (const [name, count, instances] of [['drawArrays', 2], ['drawElements', 1], ['drawRangeElements', 3],
      ['drawArraysInstanced', 2, 3], ['drawElementsInstanced', 1, 4]]) {
      const draw = type.prototype[name];
      if (!draw) continue;
      type.prototype[name] = function (...a) {
        if (this.canvas.parentNode && this.canvas.parentNode.id === 'stage') {
          const n = a[count], copies = instances === undefined ? 1 : a[instances];
          __gl.calls++;
          __gl.context = this;
          __gl.triangles += copies * (a[0] === 4 ? n / 3 : a[0] === 5 || a[0] === 6 ? n - 2 : 0);
        }
        return draw.apply(this, a);
      };
    }
  }
})();`;

// The app's socket is replaced, so nothing but this tool drives the page.
const SOCKET_STUB = `window.WebSocket = class { send() {} close() {} };`;

// Runs in the page. One 16 ms step of one scenario, with the messages the app would send in it.
const STEP = `window.__step = (scenario, i) => {
  const clock = () => Performance.prototype.now.call(performance);
  if (scenario !== 'idle') {
    if (i % 2 === 0) {
      const vowel = (i >> 3) % 5;
      buddy.message({ t: 'mouth', open: [0, .35, .7, .95, .6, .2][(i >> 1) % 6], v: [0, 1, 2, 3, 4].map(n => +(n === vowel)) });
    }
    if (i === 0) buddy.message({ t: 'mood', mood: 'happy', level: .5 });
  }
  if (scenario === 'playing') {
    buddy.message({ t: 'move', dx: Math.round(14 * Math.sin(i * .11)), dy: Math.round(9 * Math.cos(i * .07)) });
    if (i % 8 === 0) buddy.message({ t: 'block', id: (i / 8) % 11, down: true });
    if (i % 8 === 4) buddy.message({ t: 'block', id: ((i - 4) / 8) % 11, down: false });
  }
  __gl.calls = 0; __gl.triangles = 0;
  const start = clock();
  window.__advance(16);
  const ran = clock();
  if (!__gl.calls) return null;
  __gl.context.readPixels(0, 0, 1, 1, __gl.context.RGBA, __gl.context.UNSIGNED_BYTE, new Uint8Array(4));
  return { calls: __gl.calls, triangles: __gl.triangles, main: ran - start, frame: clock() - start };
};
// Steps until \`frames\` frames were drawn, all in one go so that the page stays warm.
window.__run = (scenario, frames) => {
  const drawn = [];
  let steps = 0;
  for (; drawn.length < frames && steps < frames * 4; steps++) { const step = window.__step(scenario, steps); if (step) drawn.push(step); }
  return { drawn, steps };
};`;

const config = extra => JSON.stringify({ t: 'config', scene: 'over', wear: 'shu', mood: 'auto', ambient: 'rest', sleepAfter: 0,
  show: { cat: 1, coffee: 1, lamp: 1, table: 1, mouse: 1, kb: 1 }, ...extra });

async function options() {
  const context = { window: {} };
  vm.runInNewContext(await readFile(path.join(repo, 'overlay/options.js'), 'utf8'), context);
  return context.window.ATORIE_OPTIONS;
}

const median = list => list.slice().sort((a, b) => a - b)[list.length >> 1];
const mean = list => list.reduce((a, b) => a + b, 0) / list.length;

export async function measure({ root = path.join(repo, 'overlay'), width = 1100, height = 760,
  swiftshader = false, live = false, matrix = false, level, frames = swiftshader ? 60 : 900 } = {}) {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'atorie-cost-'));
  const chromeArgs = swiftshader ? ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] : [];
  const shared = { root, width, height, chromeArgs };
  const result = { width, height, swiftshader, scenarios: {} };
  const fix = level === undefined ? '' : `buddy.quality(${level});`;
  const load = [{ name: 'cost', query: '?stream', capture: false, advance: 16 }];
  try {
    await runShots(temp, load, {
      ...shared,
      initScript: SOCKET_STUB + COUNTER + STEP,
      finish: async ({ evalJs, navigate, origin }) => {
        for (const scenario of ['idle', 'talking', 'playing']) {
          await navigate(`${origin}/?stream`);
          // settle: eases finish and the page sees that nothing has happened for a while
          await evalJs(`(()=>{const draw=buddy.render;buddy.render=()=>{};buddy.message(${config()});window.__advance(8000);${fix}buddy.render=draw})()`);
          const { drawn, steps } = await evalJs(`window.__run(${JSON.stringify(scenario)}, ${frames})`);
          const of = key => drawn.map(d => d[key]);
          result.scenarios[scenario] = {
            calls: Math.max(...of('calls')), triangles: Math.max(...of('triangles')),
            meanCalls: mean(of('calls')), meanTriangles: mean(of('triangles')),
            mainMs: mean(of('main')), frameMs: median(of('frame')),
            drawnPerSecond: drawn.length / (steps * .016),
          };
        }
        if (matrix) {
          const { scene, wear } = await options();
          let worst = { calls: 0, triangles: 0 };
          await navigate(`${origin}/?stream`);
          if (fix) await evalJs(fix);
          for (const s of scene) for (const w of wear) {
            // one frame, straight after a config, so that it draws the shadow map too
            const step = await evalJs(`buddy.message(${config({ scene: s, wear: w })});window.__advance(32);
              buddy.message(${config({ scene: s, wear: w })});__gl.calls=0;__gl.triangles=0;window.__advance(16);
              ({calls:__gl.calls,triangles:__gl.triangles})`);
            if (step.calls > worst.calls) worst = { ...worst, calls: step.calls, callsAt: `${s}/${w}` };
            if (step.triangles > worst.triangles) worst = { ...worst, triangles: step.triangles, trianglesAt: `${s}/${w}` };
          }
          result.matrix = worst;
        }
      },
    });
    if (live) {
      await runShots(temp, [{ name: 'live', query: '?stream', capture: false }], {
        ...shared, fakeClock: false, initScript: SOCKET_STUB + COUNTER,
        finish: async ({ evalJs }) => {
          for (const talking of [false, true]) {
            const fps = await evalJs(`new Promise(done => {
              buddy.message(${config()});
              let frames = 0, i = 0, from = 0, calls = 0;
              const talk = ${talking} && setInterval(() => { i++; buddy.message({ t: 'mouth', open: [0, .35, .7, .95, .6, .2][i % 6], v: [1, 0, 0, 0, 0] }); }, 32);
              const count = now => {
                if (__gl.calls !== calls) { calls = __gl.calls; if (from) frames++; }
                // the first 4 s let automatic quality settle
                if (!from && now > start + 4000) from = now;
                if (from && now > from + 5000) { clearInterval(talk); return done(frames * 1000 / (now - from)); }
                requestAnimationFrame(count);
              };
              const start = performance.now();
              requestAnimationFrame(count);
            })`);
            const quality = await evalJs('window.buddy.quality ? window.buddy.quality().level : null');
            result.scenarios[talking ? 'talking' : 'idle'].liveFps = fps;
            result.scenarios[talking ? 'talking' : 'idle'].quality = quality;
          }
        },
      });
    }
    return result;
  } finally {
    await rm(temp, { recursive: true, force: true });
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2), value = name => args.includes(name) ? args[args.indexOf(name) + 1] : undefined;
  const [width, height] = (value('--size') || '1100x760').split('x').map(Number);
  const log = console.log;
  console.log = () => {};
  measure({ root: value('--root') && path.resolve(value('--root')), width, height,
    swiftshader: args.includes('--swiftshader'), live: args.includes('--live'), matrix: args.includes('--matrix'),
    frames: value('--frames') && Number(value('--frames')), level: value('--level') && Number(value('--level')) })
    .then(result => {
      console.log = log;
      if (args.includes('--json')) return log(JSON.stringify(result, null, 2));
      log(`${width}x${height} ?stream, ${result.swiftshader ? 'software WebGL (SwiftShader)' : 'GPU'}`);
      for (const [name, r] of Object.entries(result.scenarios)) {
        log(`${name.padEnd(8)} ${String(r.calls).padStart(4)} draw calls  ${String(Math.round(r.triangles)).padStart(7)} triangles  ` +
          `main ${r.mainMs.toFixed(2)} ms  frame ${r.frameMs.toFixed(1)} ms  ${r.drawnPerSecond.toFixed(0)} frames/s asked` +
          (r.liveFps === undefined ? '' : `  live ${r.liveFps.toFixed(1)} fps${r.quality === null ? '' : ` at quality ${r.quality}`}`));
      }
      if (result.matrix) log(`worst of every outfit and scene: ${result.matrix.calls} draw calls (${result.matrix.callsAt}), ` +
        `${result.matrix.triangles} triangles (${result.matrix.trianglesAt})`);
    })
    .catch(error => { console.log = log; console.error(error.message); process.exitCode = 1; });
}
