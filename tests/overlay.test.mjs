import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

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
