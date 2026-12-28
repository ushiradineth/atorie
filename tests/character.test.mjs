import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import vm from 'node:vm';
import test from 'node:test';
import { comparePng, describeDifference, navigate, runShots } from '../tools/shots.mjs';

// Decoded shots may differ by a step of up to 8 on any channel, on at most 200 pixels, and no 4-connected
// group of differing pixels may exceed 16. Measured noise: 1-6 steps, 2-104 scattered pixels, groups of a few.
// A recoloured part or a moved edge is one group of 60+ pixels, so it fails even at a 3-step change.
const TOLERANCE = { maxStep: 8, maxPixels: 200, maxCluster: 16 };

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const exec = promisify(execFile);
const context = { window: {} };
vm.runInNewContext(await readFile(path.join(repo, 'overlay/options.js'), 'utf8'), context);
const { chooseMood, blendMouth, placeMouth, sliceTriangles } = context.window.MOPE_CHARACTER;
const plain = value => JSON.parse(JSON.stringify(value));
const choose = value => plain(chooseMood(value));

test('pure: manual, sleep, voice, keyboard and neutral priority', () => {
  const angry = { voice: true, mood: 'angry', level: .5, heat: 1.2 };
  assert.deepEqual(choose(angry), { mood: 'angry', level: .5 });
  assert.deepEqual(choose({ ...angry, asleep: true }), { mood: 'sleep', level: 1 });
  for (const manual of ['neutral', 'happy', 'angry', 'surprised', 'sad', 'hype', 'sleep']) {
    assert.deepEqual(choose({ ...angry, asleep: true, manual }), { mood: manual, level: 1 });
  }
  for (const override of [{ voice: false }, { enabled: false }, { mood: 'neutral' }, { level: 0 }]) {
    assert.deepEqual(choose({ ...angry, ...override }), { mood: 'hype', level: 1 });
  }
  assert.deepEqual(choose({ heat: .95 }), { mood: 'neutral', level: 0 });
  assert.deepEqual(choose({ heat: .951 }), { mood: 'hype', level: 1 });
});

test('pure: vowel sizes, weighted blending and opening scale', () => {
  const expected = [[1, 1.2], [1.2, .5], [.5, .6], [1.25, .75], [.75, 1]];
  for (let i = 0; i < 5; i++) for (const open of [0, .3, .6, 1]) {
    const shape = blendMouth(open, expected.map((_, j) => +(i === j)));
    assert.ok(Math.abs(shape.width - expected[i][0] * .19 * open ** .6) < 1e-12);
    assert.ok(Math.abs(shape.height - expected[i][1] * .2 * open ** .6) < 1e-12);
  }
  const mix = blendMouth(.6, [.7, .1, 0, .2, 0]);
  const a = blendMouth(.6, [1, 0, 0, 0, 0]), b = blendMouth(.6, [0, 1, 0, 0, 0]), c = blendMouth(.6, [0, 0, 0, 1, 0]);
  assert.ok(Math.abs(mix.width - (.7 * a.width + .1 * b.width + .2 * c.width)) < 1e-12);
  assert.ok(Math.abs(mix.height - (.7 * a.height + .1 * b.height + .2 * c.height)) < 1e-12);
  assert.equal(mix.teeth, .1 + .2);
  assert.equal(mix.tongue, .7 + .2);
  assert.deepEqual(plain(blendMouth(1, [0, 0, 0, 0, 0])), plain(blendMouth(1, [1, 0, 0, 0, 0])));
  const quiet = blendMouth(.3, [1, 0, 0, 0, 0]), loud = blendMouth(1, [1, 0, 0, 0, 0]);
  assert.ok(quiet.width / loud.width > .48, 'quiet speech remains clearly open');
  assert.ok(quiet.width < loud.width, 'quiet speech remains milder than loud speech');
});

test('pure: overlay inline scripts parse', async () => {
  const html = await readFile(path.join(repo, 'overlay/index.html'), 'utf8');
  for (const [, code] of html.matchAll(/<script(?:\s[^>]*)?>([\s\S]*?)<\/script>/g)) new vm.Script(code);
});

test('pure: constrained openings request pose space instead of becoming unreadable', () => {
  for (const floor of [-.6, -.45, -.3, -.2]) for (const ceiling of [-.1, 0, .15]) {
    for (const height of [0, .04, .1, .17, .24]) {
      const placed = placeMouth(height, floor, ceiling);
      assert.ok(placed.height <= height);
      assert.ok(placed.height >= Math.min(height, .06));
      if (!placed.raise) {
        assert.ok(placed.bottom >= floor - 1e-12);
        assert.ok(placed.bottom + 2 * placed.height <= ceiling + 1e-12);
      }
      if (height * 2 <= ceiling - floor) assert.equal(placed.height, height);
    }
  }
  const tight = placeMouth(.2, .1, 0);
  assert.equal(tight.height, .06, 'an open mouth never collapses to zero height');
  assert.ok(tight.raise > 0, 'tight space requests a pose adjustment instead of hiding');
});

test('pure: projected triangles are clipped at the actual mouth width', () => {
  const triangle = [-2, -1, 2, -1, 0, 2], indices = [0, 1, 2];
  const narrow = sliceTriangles(triangle, indices, .8, 1.2);
  assert.ok(Math.abs(narrow.bottom + 1) < 1e-12);
  assert.ok(Math.abs(narrow.top - .8) < 1e-12, 'vertices outside the mouth strip cannot set the eye boundary');
  assert.equal(sliceTriangles(triangle, indices, 3, 4), null);
  assert.deepEqual(plain(sliceTriangles(triangle, indices, -3, 3)), { bottom: -1, top: 2 });
});

test('pure: navigation waits past a complete old document and a destroyed context', async () => {
  const document = () => {
    const page = vm.createContext({ document: { readyState: 'complete' }, buddy: {} });
    page.window = page;
    return page;
  };
  let page = document(), started = false, polls = 0;
  await navigate({
    async call(method) {
      assert.equal(method, 'Page.navigate'); started = true;
      return { result: { loaderId: 'new' } };
    },
    async evalJs(code) {
      if (started) {
        polls++;
        if (polls === 2) throw new Error('Execution context was destroyed.');
        if (polls === 3) page = document();
      }
      return vm.runInContext(code, page);
    },
  }, 'http://127.0.0.1/new');
  assert.equal(polls, 3, 'old readyState must not satisfy navigation');
});

const socketStub = `window.__sockets=[];window.WebSocket=class {
  constructor(){window.__sockets.push(this)}
  send(){} close(){this.onclose?.()}
};`;

function visibilityMatrix() {
  buddy.apply({ scene: 'over', mood: 'auto', sleepAfter: 0, ambient: 'rest' });
  buddy.message({ t: 'state', kb: true, mouse: true, voice: true });
  buddy.render = () => {};
  const directions = [[.5,.5],[0,0],[0,1],[1,0],[1,1]];
  const cases = ['neutral','happy','hype','angry','sad','surprised','laugh','sleep'];
  let samples = 0;
  const check = label => {
    const result = buddy.mouthCheck();
    if (!result.visible || result.pixels.height < 5 || result.violations.length) {
      throw new Error(`${label}: ${JSON.stringify(result)}`);
    }
    samples++;
  };
  const hold = label => {
    window.__advance(144); check(label); // a corner's mouth may appear after its first 130 ms of room
    for (let frame = 0; frame < 6; frame++) { window.__advance(16); check(label); }
  };
  for (const wear of ['none','hoodie','lantern']) for (const mood of cases) for (const [i, [x,y]] of directions.entries()) {
    buddy.hush(); buddy.apply({ wear, mood: mood === 'sleep' ? 'sleep' : 'auto' });
    buddy.voiceMood(mood === 'sleep' || mood === 'laugh' ? 'neutral' : mood, i % 2 ? .5 : 1);
    if (mood === 'laugh') buddy.laugh(true, i % 2 ? .5 : 1);
    if (['neutral','sad','sleep'].includes(mood)) buddy.mouth(.6,[1,0,0,0,0]);
    buddy.mouse(x,y);
    hold(`${wear}/${mood}/${x},${y}`);
  }
  for (const wear of ['none','hoodie']) for (let vowel = 0; vowel < 5; vowel++) for (const [x,y] of directions.slice(1)) {
    buddy.hush(); buddy.apply({ wear, mood: 'auto' }); buddy.mouse(x,y);
    buddy.mouth(.3,[0,0,0,0,0].map((_, i) => +(i === vowel)));
    hold(`${wear}/vowel-${vowel}/${x},${y}`);
  }
  return { samples };
}

// Every 16 ms frame from the first one after the mouse settles: the mouth never crosses the bridge,
// eyes or collar (mouthCheck), the face centre moves at most 5 px, and a mouth that should show
// appears within 130 ms in a corner (16 ms centred). Surprised starts in the low corners also add
// the expression's own body jump, which moves the face about 4.4 px on its own, so they get 6 px.
function speechSafety() {
  const syllables = open => i => { if (i % 8 === 0) buddy.mouth(i % 16 ? 0 : open, [1, 0, 0, 0, 0]); };
  const held = open => i => { if (i === 0) buddy.mouth(open, [1, 0, 0, 0, 0]); };
  const start = name => i => { if (i === 0) { if (name === 'laugh') buddy.laugh(true, 1); else buddy.voiceMood(name, 1); } };
  const cases = [
    ['centre, aa .9/0 syllables', .5, .5, 96, syllables(.9), 5],
    ['low-right, aa .9/0 syllables', 1, 1, 96, syllables(.9), 5],
    ['low-right, aa .5/0 syllables', 1, 1, 96, syllables(.5), 5],
    ['low-left, aa held .9', 0, 1, 48, held(.9), 5],
    ['low-left, surprised starts', 0, 1, 48, start('surprised'), 6],
    ['low-right, hype starts', 1, 1, 48, start('hype'), 5],
    ['bottom-centre, aa held .9', .5, 1, 48, held(.9), 5],
  ];
  for (const [x, y] of [[0, 0], [1, 0], [0, 1], [1, 1]]) for (const name of ['happy', 'hype', 'angry', 'surprised', 'laugh']) {
    const limit = name === 'surprised' && y === 1 ? 6 : 5;
    cases.push([`corner (${x},${y}), ${name} starts`, x, y, 48, start(name), limit]);
  }
  const results = {};
  for (const [label, x, y, frames, step, limit] of cases) {
    buddy.hush(); buddy.apply({ wear: 'none', scene: 'over', mood: 'auto', sleepAfter: 0, ambient: 'rest' });
    buddy.mouse(x, y); window.__advance(2000);
    const centre = () => { const f = buddy.picture().face; return (f.y + f.bottom) / 2; };
    let previous = centre(), worst = 0, bad = 0, firstVisible = null;
    for (let i = 0; i < frames; i++) {
      step(i); window.__advance(16);
      const next = centre(); worst = Math.max(worst, Math.abs(next - previous)); previous = next;
      const check = buddy.mouthCheck();
      if (check.violations.length) bad++;
      if (check.visible && firstVisible === null) firstVisible = (i + 1) * 16;
    }
    results[label] = { bad, worst, firstVisible, limit };
  }
  return results;
}

async function exercise({ evalJs, call, origin, navigate }) {
  async function load(reduced = false, stream = true) {
    await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: reduced ? 'reduce' : 'no-preference' }] });
    await navigate(`${origin}/${stream ? '?stream' : ''}`);
  }
  const image = () => evalJs('buddy.picture().image');
  const voiceOn = `buddy.message({t:'mouth',open:1,v:[.7,.1,0,.2,0]});
    buddy.message({t:'mood',mood:'angry',level:1});buddy.message({t:'laugh',on:true});`;
  // Each reset takes the real socket/message route; compare to a fresh page at the same clock time.
  for (const reset of ["buddy.message({t:'hush'})", "buddy.message({t:'state',kb:false,mouse:false,voice:false})", 'window.__sockets[0].close()']) {
    await load();
    await evalJs('window.__advance(1000);window.__advance(10000)');
    const baseline = await image();
    await load();
    await evalJs(`${voiceOn}window.__advance(1000);${reset};window.__advance(10000);`);
    assert.equal(await image(), baseline, `${reset} must settle to the voice-off picture`);
    const pose = await evalJs('buddy.picture().pose');
    assert.equal(pose.mouth, 0); assert.equal(pose.laugh, 0); assert.equal(pose.mood, 'neutral');
    assert.equal(pose.headY, 0); assert.equal(pose.tilt, 0); assert.equal(pose.follow, 0);
  }
  await load();
  await evalJs(`buddy.block(0,true);${voiceOn}window.__sockets[0].close();window.__advance(1500)`);
  assert.equal(await evalJs('buddy.picture().pose.held'), 0, 'socket close releases keys too');
  await load();
  await evalJs(`buddy.block(0,true);${voiceOn}buddy.message({t:'hush'});window.__advance(1500)`);
  assert.equal(await evalJs('buddy.picture().pose.held'), 1, 'hush preserves typing');
  await load();
  await evalJs(`buddy.message({t:'state',kb:true,mouse:false,voice:true});buddy.block(0,true);${voiceOn}
    buddy.message({t:'state',kb:true,mouse:false,voice:false});window.__advance(1500)`);
  assert.equal(await evalJs('buddy.picture().pose.held'), 1, 'a voice-only state change preserves typing');
  const fallAsleep = "buddy.render=()=>{};buddy.apply({sleepAfter:1});buddy.message({t:'state',kb:true,mouse:false,voice:true});window.__advance(6000)";
  await load(true, false);
  await evalJs(`${fallAsleep};buddy.click(1);window.__advance(2000)`);
  const activityPose = await evalJs('buddy.picture().pose');
  await load(true, false);
  await evalJs(fallAsleep);
  assert.equal(await evalJs('buddy.picture().pose.selected.mood'), 'sleep');
  const sleeping = await image();
  await evalJs('buddy.mouth(.8,[1,0,0,0,0]);window.__advance(2000)');
  assert.notEqual(await image(), sleeping, 'speech wakes the sleeping character');
  assert.ok((await evalJs('buddy.picture().pose.headY')) > 0);
  assert.equal(await evalJs('buddy.picture().pose.selected.mood'), 'neutral');
  assert.ok((await evalJs('buddy.picture().pose.sleep')) < .01, 'speech clears the sleep blend');
  const speechPose = await evalJs('buddy.picture().pose');
  // Waking retains a small sleep blend. Compare against a non-voice wake at the same frame steps.
  assert.ok(Math.abs(speechPose.headRoll - activityPose.headRoll) < 1e-6, 'reduced motion suppresses phrase tilting');
  assert.ok(Math.abs(speechPose.bodyX - activityPose.bodyX) < 1e-6, 'reduced motion suppresses body follow-through');
  await load(true);
  await evalJs(`${fallAsleep};buddy.click(1);window.__advance(2000)`);
  const streamActivity = await evalJs('buddy.picture().pose');
  await load(true);
  await evalJs(`${fallAsleep};buddy.mouth(.8,[1,0,0,0,0]);window.__advance(2000)`);
  const streamSpeech = await evalJs('buddy.picture().pose');
  assert.ok(Math.abs(streamSpeech.headRoll - streamActivity.headRoll) > .01, '?stream keeps phrase motion with reduced-motion media');
  assert.ok(Math.abs(streamSpeech.bodyX - streamActivity.bodyX) > .01, '?stream keeps talking body follow-through');
  await evalJs('buddy.hush();buddy.apply({sleepAfter:0});window.__advance(4000)');
  const neutral = await image();
  for (const mood of ['happy', 'hype', 'angry', 'sad', 'surprised']) {
    await evalJs(`buddy.hush();buddy.voiceMood(${JSON.stringify(mood)},1);window.__advance(2000)`);
    assert.notEqual(await image(), neutral, `${mood} visibly differs from neutral`);
    assert.equal(await evalJs('buddy.picture().pose.selected.mood'), mood);
  }
  await evalJs("buddy.voiceMood('angry',.5);buddy.apply({voiceMood:0});window.__advance(2000)");
  assert.equal(await evalJs('buddy.picture().pose.selected.mood'), 'neutral', 'voiceMood disables automatic emotion');
  await evalJs("buddy.apply({voiceMood:1,colors:{skin:'#aabbcc',hair:'#123456'}});window.__advance(1000)");
  assert.deepEqual(await evalJs('buddy.picture().colors'), { brow: '123456', cheek: 'b6abff' }, 'new hair and skin parts follow their palette');
  await evalJs('buddy.apply({colors:{}})');
  for (const mood of ['neutral', 'happy', 'angry', 'surprised']) {
    await evalJs(`buddy.hush();buddy.apply({mood:${JSON.stringify(mood)}});window.__advance(2000)`);
    if (mood !== 'neutral') assert.notEqual(await image(), neutral, `${mood} works without voice`);
  }
  await evalJs("buddy.apply({mood:'auto'});buddy.hush();window.__advance(3000)");
  const mouths = [], mouthBounds = [];
  for (let i = 0; i < 5; i++) {
    await evalJs(`buddy.mouth(1,${JSON.stringify([0, 0, 0, 0, 0].map((_, j) => +(j === i)))});window.__advance(64)`);
    assert.ok((await evalJs('buddy.picture().pose.mouth')) > .95, 'opening eases quickly');
    await evalJs('window.__advance(448)');
    mouths.push(await image());
    const rect = await evalJs('buddy.picture().features.mouth');
    assert.ok(rect, 'the voice mouth is visible');
    mouthBounds.push({ width: rect.right - rect.x, height: rect.bottom - rect.y });
  }
  assert.equal(new Set(mouths).size, 5, 'all five vowels render differently');
  assert.ok(mouthBounds[0].height > mouthBounds[1].height * 1.5, 'aa is taller than ih');
  assert.ok(mouthBounds[1].width > mouthBounds[2].width * 1.8, 'ih is wider than ou');
  assert.ok(mouthBounds[4].height > mouthBounds[2].height * 1.3, 'oh is taller than ou');
  await evalJs('buddy.mouth(0,[1,0,0,0,0]);window.__advance(64)');
  assert.ok((await evalJs('buddy.picture().pose.mouth')) < .05, 'closing does not mask consonants');
  await evalJs('buddy.hush();buddy.mouth(NaN,[1,0,0,0,0]);buddy.mouth(1,[1,1,1,1,1]);buddy.voiceMood("invalid",1);buddy.laugh("yes");window.__advance(3000)');
  assert.equal(await evalJs('buddy.picture().pose.mouth'), 0, 'invalid messages are ignored');
  await load();
  await evalJs(`(${visibilityMatrix.toString()})()`);
  assert.deepEqual(await evalJs('window.__errs'), [], 'no page errors in character scenarios');
}

// The approved overlay is commit ad87210 in the mope repository and cc92a98 in this one. Use whichever exists here.
async function approvedBaseline() {
  for (const ref of ['ad87210', 'cc92a98']) {
    try {
      await exec('git', ['cat-file', '-e', `${ref}^{commit}`], { cwd: repo });
      return ref;
    } catch {}
  }
  throw new Error('approved baseline not found: neither commit ad87210 nor cc92a98 exists in this repository');
}

test('browser: match the approved baseline; resets and expressions work', { timeout: 60_000 }, async t => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'mope-character-'));
  t.after(() => rm(temp, { recursive: true, force: true }));
  // Archive the approved baseline into this task's temporary directory, never the other live checkout.
  const baseline = await approvedBaseline();
  const { stdout: archive } = await exec('git', ['archive', baseline, 'overlay'], { cwd: repo, encoding: 'buffer', maxBuffer: 8 * 1024 * 1024 });
  const tar = path.join(temp, 'baseline.tar');
  await writeFile(tar, archive);
  await exec('tar', ['-xf', tar, '-C', temp]);
  const specs = [];
  for (const query of ['?stream', '']) {
    let first = true;
    for (const scene of context.window.MOPE_OPTIONS.scene) for (const wear of context.window.MOPE_OPTIONS.wear) {
      specs.push({ name: `${query ? 'stream' : 'playground'}-${scene}-${wear}`, query,
        reuse: !first, advance: first ? 1500 : 16,
        js: `buddy.apply(${JSON.stringify({ wear, scene, mood: 'auto', ambient: 'rest', sleepAfter: 0 })})` });
      first = false;
    }
  }
  const shoot = async tag => {
    const before = path.join(temp, `before${tag}`), after = path.join(temp, `after${tag}`);
    await Promise.all([
      runShots(before, specs, { root: path.join(temp, 'overlay'), initScript: socketStub }),
      runShots(after, specs, { initScript: socketStub, finish: exercise }),
    ]);
    return { before, after };
  };
  // Fast path: identical bytes. Rendering noise has been seen as a few pixels off by one step, so when any
  // shot differs by bytes both sides are rendered once more and the retake is judged on decoded pixels.
  let shots = await shoot('');
  const differing = [];
  for (const { name } of specs) {
    if (!(await readFile(path.join(shots.after, name + '.png'))).equals(await readFile(path.join(shots.before, name + '.png')))) differing.push(name);
  }
  if (differing.length) {
    t.diagnostic(`bytes differed on ${differing.length} shot(s): ${differing.join(', ')}; rendering both sides again`);
    shots = await shoot('-retake');
  }
  const failures = [];
  for (const { name } of specs) {
    const result = comparePng(await readFile(path.join(shots.after, name + '.png')), await readFile(path.join(shots.before, name + '.png')), TOLERANCE);
    if (!result.same) failures.push(`${name}: ${describeDifference({ ...result, ...TOLERANCE })}`);
  }
  assert.deepEqual(failures, [], `voice-off pixels changed${differing.length ? ` (bytes differed first on ${differing.length} shot(s), retaken)` : ''}`);
});

test('browser: the mouth never crosses bridge, eyes or collar, and the head stays under 5 px a frame', { timeout: 180_000 }, async t => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'mope-speech-'));
  t.after(() => rm(temp, { recursive: true, force: true }));
  let results;
  await runShots(temp, [{ name: 'speech', query: '?stream', capture: false }], {
    initScript: socketStub,
    finish: async ({ evalJs }) => { results = await evalJs(`(${speechSafety.toString()})()`); },
  });
  for (const [label, r] of Object.entries(results)) {
    assert.equal(r.bad, 0, `${label}: the mouth crossed the bridge, eyes or collar on ${r.bad} frames`);
    assert.ok(r.worst <= r.limit, `${label}: the head moved ${r.worst.toFixed(2)} px in one frame (limit ${r.limit})`);
    assert.notEqual(r.firstVisible, null, `${label}: the mouth never showed`);
    const delay = label.startsWith('centre') ? 16 : 130;
    assert.ok(r.firstVisible <= delay, `${label}: the first visible mouth took ${r.firstVisible} ms (limit ${delay})`);
  }
});
