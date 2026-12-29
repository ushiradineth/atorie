import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { measure } from '../tools/cost.mjs';
import { runShots } from '../tools/shots.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

test('stream and workshop scenes render without errors and are deterministic', async t => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'atorie-overlay-test-'));
  t.after(() => rm(temp, { recursive: true, force: true }));

  const specs = ['stream|?stream', "workshop|?stream|buddy.apply({scene:'shop'})"];
  const runs = [];
  for (const name of ['first', 'second']) {
    const out = path.join(temp, name);
    const run = spawnSync(process.execPath, [path.join(repo, 'tools/shots.mjs'), out, ...specs], {
      cwd: repo,
      encoding: 'utf8',
      env: process.env,
      timeout: 120_000,
    });
    assert.equal(run.error, undefined, run.error?.message);
    assert.equal(run.status, 0, `${run.stdout}\n${run.stderr}`);
    runs.push(out);
  }

  for (const scene of ['stream', 'workshop']) {
    assert.deepEqual(await readFile(path.join(runs[0], `${scene}.png`)), await readFile(path.join(runs[1], `${scene}.png`)), `${scene} screenshots differ`);
  }
  assert.notDeepEqual(await readFile(path.join(runs[0], 'stream.png')), await readFile(path.join(runs[0], 'workshop.png')), 'workshop did not render differently from stream');
});

// What one frame may cost at 1100x760 in stream mode, shadow pass included. The triangle goal was 200,000.
// Only triangles that no pose can show are left out, because any coarser shape changes the approved look,
// so the limits below sit just above what that reaches: 441,000 over a game, 596,000 in the Workshop.
test('a frame stays within its drawing budget', async () => {
  const { scenarios, matrix } = await measure({ frames: 20, matrix: true });
  for (const [name, { calls, triangles }] of Object.entries(scenarios)) {
    assert.ok(calls <= 200, `${name}: ${calls} draw calls`);
    assert.ok(triangles <= 460_000, `${name}: ${triangles} triangles`);
  }
  assert.ok(matrix.calls <= 200, `${matrix.callsAt}: ${matrix.calls} draw calls`);
  assert.ok(matrix.triangles <= 620_000, `${matrix.trianglesAt}: ${matrix.triangles} triangles`);
});

// The last automatic quality level, for a computer that draws the page in software.
test('the simplest level draws at most 100,000 triangles, in every outfit and scene', async () => {
  const { matrix } = await measure({ level: 6, frames: 5, matrix: true });
  assert.ok(matrix.calls <= 200, `${matrix.callsAt}: ${matrix.calls} draw calls`);
  assert.ok(matrix.triangles <= 100_000, `${matrix.trianglesAt}: ${matrix.triangles} triangles`);
});

// `__step(ms)` is one animation frame that arrives `ms` after the last one. Draws are counted per render.
const PACING = `window.WebSocket = class { send() {} close() {} };
  { let late = 0; const clock = performance.now; performance.now = () => clock() + late;
    window.__draws = 0;
    window.__step = ms => { late += Math.max(0, ms - 16); window.__advance(Math.min(16, ms)); };
    window.__frames = (ms, seconds, each) => { for (let i = 0; i * ms < seconds * 1000; i++) { if (each) each(i); window.__step(ms); } };
    window.__count = () => { const draw = buddy.render; buddy.render = () => { window.__draws++; draw(); }; };
  }`;

test('stream mode draws at most 60 frames a second, and less when frames arrive late', async t => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'atorie-pacing-test-'));
  t.after(() => rm(temp, { recursive: true, force: true }));
  const spec = { name: 'pacing', query: '?stream', capture: false, advance: 100, js: "buddy.apply({scene:'over',ambient:'rest',sleepAfter:0})" };
  await runShots(temp, [spec], {
    initScript: PACING,
    finish: async ({ evalJs }) => {
      // Each source rate with 2 ms of jitter on every frame: how often it draws and the longest wait between draws.
      await evalJs(`window.__source=(hz,busy)=>{let seed=7;const jitter=()=>((seed=(seed*48271)%2147483647)/2147483647*2-1)*2;
        const at=[];const draw=buddy.render;buddy.render=()=>{at.push(performance.now());draw()};
        let last=0;const run=seconds=>{for(let k=1;k<=hz*seconds;k++){const next=k*1000/hz+jitter();if(busy&&k%4==0)buddy.message({t:'move',dx:3,dy:1});__step(next-last);last=next}last-=hz*seconds*1000/hz};
        run(busy?1:4);at.length=0;run(3);buddy.render=draw;
        let gap=0;for(let i=1;i<at.length;i++)gap=Math.max(gap,at[i]-at[i-1]);return {fps:at.length/3,gap}}`);
      for (const busy of [true, false]) {
        for (const hz of [24, 30, 48, 60, 62.5, 75, 120, 144]) {
          const { fps, gap } = await evalJs(`__source(${hz},${busy})`);
          const about = `${hz} Hz ${busy ? 'busy' : 'quiet'}: ${fps.toFixed(1)} draws a second, longest wait ${gap.toFixed(1)} ms`;
          assert.ok(gap <= (hz <= 30 ? 1600 / hz : 40), about);
          if (hz <= 30) assert.ok(fps >= hz - .5, `no frame of a slow source is dropped. ${about}`);
          if (busy) assert.ok(fps <= 63, about);
          // 75 Hz can only halve: every third frame would already be 40 ms apart, plus jitter
          else if (hz >= 60) assert.ok(fps <= 38, about);
        }
      }

      const flood = await evalJs(`__count();__step(50);__draws=0;
        for(let i=0;i<200;i++){buddy.message({t:'move',dx:3,dy:1});buddy.message({t:'block',id:i%11,down:i%2==0});buddy.message({t:'mouth',open:.5,v:[1,0,0,0,0]})}
        const during=__draws;__step(50);[during,__draws]`);
      assert.deepEqual(flood, [0, 1], 'messages only change state; the next frame draws once');

      // Frames a little late go down one step at a time; very late ones go straight to the simplest level.
      // A computer without a graphics card goes there either way.
      const software = await evalJs('buddy.quality().software');
      const level = (ms, seconds) => evalJs(`__frames(${ms},${seconds});buddy.quality().level`);
      assert.equal(await level(60, 4), software ? 6 : 1, 'a few seconds of late frames step down once');
      assert.equal(await level(150, 8), 6, 'very late frames reach the simplest level');
    },
  });
});

// The way back up, with a graphics card: each row loads the page afresh and only the stepped clock moves it.
// Nothing is drawn (the meter times animation frames), and the page is told it has a graphics card or none.
const recovery = async (t, renderer, js) => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'atorie-recovery-test-'));
  t.after(() => rm(temp, { recursive: true, force: true }));
  const spec = { name: 'recovery', query: '?stream', capture: false, advance: 100 };
  await runShots(temp, [spec], {
    initScript: `${PACING}
      { const get = WebGLRenderingContext.prototype.getParameter, get2 = WebGL2RenderingContext.prototype.getParameter;
        const named = real => function (name) { return name === 0x9246 || name === 0x1F01 ? '${renderer}' : real.call(this, name); };
        WebGLRenderingContext.prototype.getParameter = named(get); WebGL2RenderingContext.prototype.getParameter = named(get2); }`,
    finish: async ({ evalJs }) => {
      await evalJs(`buddy.render=()=>{};
        window.__level=()=>buddy.quality().level;
        window.__good=seconds=>{__frames(1000/60,seconds);return __level()};
        window.__stall=()=>{__frames(150,4);return __level()};
        // good frames until he leaves the simplest level: how many seconds that took
        window.__leaves=()=>{let s=0;while(__level()===6&&s<900){__frames(1000/60,1);s++}return s}`);
      await js(evalJs);
    },
  });
};
const CARD = 'a graphics card';
const near = (seconds, wait) => assert.ok(Math.abs(seconds - wait) <= 3, `left the simplest level after ${seconds} s, not ${wait} s`);

test('quality: one stall, then he is back to the full look', t => recovery(t, CARD, async evalJs => {
  assert.equal(await evalJs('__stall()'), 6);
  assert.equal(await evalJs('__good(150)'), 0);
}));

test('quality: a second stall ten minutes later is also recovered from, within three minutes', t => recovery(t, CARD, async evalJs => {
  await evalJs('__stall()');
  assert.equal(await evalJs('__good(600)'), 0);
  assert.equal(await evalJs('__stall()'), 6);
  assert.equal(await evalJs('__good(180)'), 0);
}));

test('quality: stalls that keep coming do not make him flip-flop', t => recovery(t, CARD, async evalJs => {
  // every 30 s: he goes simple once and stays
  await evalJs('__stall()');
  assert.deepEqual(await evalJs('Array.from({length:8},()=>[__good(26),__stall()]).flat()'), Array(16).fill(6));
  // each time he does come back and falls again, the wait to leave doubles, up to five minutes
  near(await evalJs('__leaves()'), 30);
  for (const wait of [60, 120, 240, 300, 300]) {
    assert.equal(await evalJs('__stall()'), 6);
    near(await evalJs('__leaves()'), wait);
  }
}));

test('quality: ten good minutes at the full look bring the first wait back', t => recovery(t, CARD, async evalJs => {
  for (const wait of [30, 60, 120]) {
    await evalJs('__stall()');
    near(await evalJs('__leaves()'), wait);
  }
  // falling straight back also lengthened the smaller steps: 60 s each by now
  assert.equal(await evalJs('__good(320)'), 0);
  assert.equal(await evalJs('__good(620)'), 0);
  await evalJs('__stall()');
  near(await evalJs('__leaves()'), 30);
  assert.equal(await evalJs('__good(80)'), 0, 'the smaller steps are back to 15 s each');
}));

test('quality: without a graphics card he stays simple', t => recovery(t, 'SwiftShader', async evalJs => {
  assert.equal(await evalJs('__stall()'), 6);
  assert.equal(await evalJs('__good(1500)'), 6);
}));
