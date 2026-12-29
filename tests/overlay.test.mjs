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
  const temp = await mkdtemp(path.join(os.tmpdir(), 'mope-overlay-test-'));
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
  const temp = await mkdtemp(path.join(os.tmpdir(), 'mope-pacing-test-'));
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
      // A computer without a graphics card goes there either way, and stays.
      const software = await evalJs('buddy.quality().software');
      const level = (ms, seconds) => evalJs(`__frames(${ms},${seconds});buddy.quality().level`);
      assert.equal(await level(60, 4), software ? 6 : 1, 'a few seconds of late frames step down once');
      assert.equal(await level(150, 8), 6, 'very late frames reach the simplest level');
      assert.equal(await level(1000 / 30, 40), 6, 'a short good spell does not bring it back');
      assert.equal(await level(1000 / 30, 140), software ? 6 : 0, 'a long one does, where there is a graphics card');
      // once it has come back and failed again, it stays
      await level(150, 12);
      assert.equal(await level(1000 / 30, 250), 6, 'it never goes back and forth');
    },
  });
});
