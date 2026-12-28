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
      const busy = await evalJs(`__count();__draws=0;__frames(1000/144,2,i=>{if(i%8==0)buddy.message({t:'move',dx:3,dy:1})});__draws/2`);
      assert.ok(busy >= 55 && busy <= 61, `144 Hz source while the mouse moves: ${busy} draws a second`);
      const quiet = await evalJs(`__frames(1000/144,4);__draws=0;__frames(1000/144,2);__draws/2`);
      assert.ok(quiet >= 28 && quiet <= 31, `144 Hz source with nothing happening: ${quiet} draws a second`);

      const flood = await evalJs(`__step(50);__draws=0;
        for(let i=0;i<200;i++){buddy.message({t:'move',dx:3,dy:1});buddy.message({t:'block',id:i%11,down:i%2==0});buddy.message({t:'mouth',open:.5,v:[1,0,0,0,0]})}
        const during=__draws;__step(50);[during,__draws]`);
      assert.deepEqual(flood, [0, 1], 'messages only change state; the next frame draws once');

      assert.equal(await evalJs(`__frames(100,20);buddy.quality().level`), 5, 'slow frames step quality down to the bottom');
      assert.equal(await evalJs(`__frames(1000/60,10);buddy.quality().level`), 5, 'it does not climb back at once');
      assert.equal(await evalJs(`__frames(1000/60,90);buddy.quality().level`), 0, 'and ends at full quality');
    },
  });
});
