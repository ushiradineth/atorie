// Browser checks for the settings panel's voice section, against tools/mock-server.mjs.
// Needs a Chrome-family browser: run inside `nix develop` (it sets CHROME), or set CHROME yourself.
// Never opens a microphone: the mock fakes all audio.
// Set ATORIE_PANEL_SHOT=1 to rewrite docs/reference/panel-voice.png.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { after, before, describe, test } from 'node:test';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const chromePath = process.env.CHROME;
const WIDTH = 300; // the narrowest the OBS dock is used at
// the first device in tools/mock-server.mjs
const USB_ID = '{0.0.1.00000000}.{5d1c0f7e-2a3b-4c5d-8e9f-0a1b2c3d4e5f}';
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

// Records every message the panel sends, so tests can check what each control sent.
const RECORDER = `(() => {
  window.__sent = [];
  const send = WebSocket.prototype.send;
  WebSocket.prototype.send = function (data) {
    try { window.__sent.push(JSON.parse(data)); } catch (_) {}
    return send.call(this, data);
  };
})();`;

function matches(actual, want) {
  if (typeof want !== 'object' || want === null) return actual === want;
  return Object.entries(want).every(([k, v]) => actual && typeof actual === 'object' && matches(actual[k], v));
}

async function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

async function startMock(env = {}) {
  const port = await freePort();
  const token = randomBytes(12).toString('hex');
  // the caller's own VOICE, TRACKING and CALIB_SPEED must not leak into the mock
  const childEnv = { ...process.env };
  for (const key of ['VOICE', 'TRACKING', 'CALIB_SPEED', 'CALIB_SAVE_MS']) delete childEnv[key];
  Object.assign(childEnv, { PORT: String(port), TOKEN: token }, env);
  const child = spawn(process.execPath, [path.join(repo, 'tools/mock-server.mjs')], { cwd: repo, env: childEnv, stdio: ['pipe', 'pipe', 'pipe'] });
  let out = '';
  child.stdout.on('data', chunk => { out += chunk; });
  child.stderr.on('data', chunk => { out += chunk; });
  const exited = new Promise(resolve => child.on('exit', resolve));
  for (let i = 0; i < 100 && !out.includes('panel:'); i++) {
    if (child.exitCode !== null) throw new Error(`mock server exited: ${out}`);
    await sleep(50);
  }
  if (!out.includes('panel:')) throw new Error(`mock server did not start: ${out}`);
  return {
    port,
    url: `http://127.0.0.1:${port}/panel?token=${token}`,
    command: line => child.stdin.write(`${line}\n`),
    stop: async () => { child.kill(); await exited; },
  };
}

async function launchChrome() {
  if (!chromePath || !existsSync(chromePath)) throw new Error('no Chrome-family browser: run inside nix develop (it sets CHROME), or set CHROME');
  const profile = await mkdtemp(path.join(os.tmpdir(), 'atorie-panel-test-'));
  const chrome = spawn(chromePath, ['--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`,
    '--hide-scrollbars', '--force-device-scale-factor=1', '--disable-gpu', '--no-first-run', '--no-default-browser-check', 'about:blank'], { stdio: 'ignore' });
  const exited = new Promise(resolve => chrome.on('exit', resolve));
  let port = 0;
  for (let i = 0; i < 200 && !port; i++) {
    await sleep(50);
    if (chrome.exitCode !== null) throw new Error(`Chrome exited with ${chrome.exitCode}`);
    try { port = Number((await readFile(path.join(profile, 'DevToolsActivePort'), 'utf8')).split('\n')[0]); } catch {}
  }
  if (!port) throw new Error('Chrome did not expose a debugging port');
  const pages = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).filter(t => t.type === 'page');
  return {
    wsUrl: pages[0].webSocketDebuggerUrl,
    stop: async () => { chrome.kill(); await exited; await rm(profile, { recursive: true, force: true }); },
  };
}

// A small DevTools client: enough to drive one page and read its state.
function connectPage(wsUrl) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(wsUrl);
    const waiting = new Map();
    const errors = [];
    let id = 0;
    ws.onmessage = e => {
      const m = JSON.parse(e.data);
      if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text);
      if (m.id && waiting.has(m.id)) { waiting.get(m.id)(m); waiting.delete(m.id); }
    };
    const call = (method, params = {}) => new Promise((res, rej) => {
      const n = ++id;
      waiting.set(n, m => (m.error ? rej(new Error(`${method}: ${m.error.message}`)) : res(m.result)));
      ws.send(JSON.stringify({ id: n, method, params }));
    });
    const evaluate = async expression => {
      const r = await call('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
      return r.result.value;
    };
    ws.onopen = () => resolve({ call, evaluate, errors, close: () => ws.close() });
    ws.onerror = reject;
  });
}

describe('panel voice section', { concurrency: false }, () => {
  let chrome, page, mock, demo;
  const started = Date.now();
  const log = [];

  // polls an in-page expression until it is true, or fails with what it was waiting for
  async function until(label, expression, ms = 4000) {
    const end = Date.now() + ms;
    for (;;) {
      const ok = await page.evaluate(expression).catch(() => false);
      if (ok) return;
      if (Date.now() > end) throw new Error(`timed out waiting for ${label}`);
      await sleep(30);
    }
  }
  const text = id => `document.getElementById(${JSON.stringify(id)}).textContent`;
  const checked = id => `document.getElementById(${JSON.stringify(id)}).checked`;
  const clickIn = id => page.evaluate(`document.getElementById(${JSON.stringify(id)}).click()`);
  const setValue = (id, value, event = 'input') => page.evaluate(`(() => {
    const el = document.getElementById(${JSON.stringify(id)});
    el.value = ${JSON.stringify(String(value))};
    el.dispatchEvent(new Event(${JSON.stringify(event)}));
  })()`);
  const sentList = () => page.evaluate('window.__sent');
  async function waitSent(want, ms = 3000) {
    const end = Date.now() + ms;
    for (;;) {
      if ((await sentList()).some(m => matches(m, want))) return;
      if (Date.now() > end) throw new Error(`panel never sent ${JSON.stringify(want)}`);
      await sleep(30);
    }
  }
  async function countSent(want) {
    return (await sentList()).filter(m => matches(m, want)).length;
  }
  async function open(server) {
    await page.call('Page.navigate', { url: server.url });
    await until('panel connected', `location.port === '${server.port}' && ${text('link')} === 'Connected'`);
  }
  // the tuning and calibration folds start closed, as a user would find them
  const openFold = id => page.evaluate(`(() => { const d = document.getElementById(${JSON.stringify(id)}); d.open = true; })()`);
  const closeFold = id => page.evaluate(`(() => { const d = document.getElementById(${JSON.stringify(id)}); d.open = false; })()`);

  before(async () => {
    chrome = await launchChrome();
    page = await connectPage(chrome.wsUrl);
    await page.call('Page.enable');
    await page.call('Runtime.enable');
    await page.call('Page.addScriptToEvaluateOnNewDocument', { source: RECORDER });
    await page.call('Emulation.setDeviceMetricsOverride', { width: WIDTH, height: 900, deviceScaleFactor: 1, mobile: false });
    // the profile takes 2.5 s to fit, so the "Saving" state can be seen and tested
    mock = await startMock({ CALIB_SPEED: '20', CALIB_SAVE_MS: '2500' });
    demo = await startMock({ VOICE: 'demo' });
  });

  after(async () => {
    page?.close();
    await mock?.stop();
    await demo?.stop();
    await chrome?.stop();
    log.push(`${((Date.now() - started) / 1000).toFixed(1)} s`);
    console.log(`panel test: ${log.join(', ')}`);
  });

  test('fits 300 px wide with no horizontal overflow, folds closed by default', async () => {
    await open(mock);
    const overflow = `(() => {
      const W = innerWidth, bad = [];
      for (const el of document.querySelectorAll('main *')) {
        if (el.closest('[hidden]')) continue;
        const r = el.getBoundingClientRect();
        if (r.width && r.right > W + 0.5) bad.push((el.id || el.tagName) + ' ' + Math.round(r.right));
      }
      return { W, scroll: document.documentElement.scrollWidth, bad };
    })()`;
    const closed = await page.evaluate(overflow);
    assert.equal(closed.scroll <= closed.W, true, `page is ${closed.scroll} px wide in a ${closed.W} px window`);
    assert.deepEqual(closed.bad, []);
    assert.equal(await page.evaluate('document.getElementById("tuning").open'), false);
    assert.equal(await page.evaluate('document.getElementById("calibration").open'), false);
    await openFold('tuning');
    await openFold('calibration');
    const opened = await page.evaluate(overflow);
    assert.equal(opened.scroll <= opened.W, true, `opened folds make the page ${opened.scroll} px wide`);
    assert.deepEqual(opened.bad, []);
    await closeFold('tuning');
    await closeFold('calibration');
    await until('voice off at start', `${checked('voice-on')} === false && ${text('voice-state')}.startsWith('Off')`);
    await until('mics asked for on open', `window.__sent.some(m => m.t === 'mics')`);
    assert.deepEqual(page.errors, []);
  });

  test('every control sends its message and the switches follow the server', async () => {
    // the click is not shown until the server says voice is on
    assert.equal(await page.evaluate(`(() => { document.getElementById('voice-on').click(); return document.getElementById('voice-on').checked; })()`), false, 'switch moved on the click');
    await until('voice on follows state', `${checked('voice-on')} === true`);
    await waitSent({ t: 'voice', on: true });
    await until('model in use', `${text('voice-state')}.includes('emotion model')`);

    // microphones: refresh and pick
    const before = await countSent({ t: 'mics' });
    await clickIn('mic-refresh');
    await until('refresh sends mics', `window.__sent.filter(m => m.t === 'mics').length > ${before}`);
    // "System default" is offered beside the two devices, and it is the initial choice
    await until('devices listed beside system default', `document.getElementById('mic').options.length === 3`);
    assert.equal(await page.evaluate(`document.getElementById('mic').value`), 'default');
    assert.equal(await page.evaluate(`document.getElementById('mic').options[0].textContent`), 'System default');
    await setValue('mic', USB_ID, 'change');
    await waitSent({ t: 'mic', id: USB_ID });
    await until('usb device picked', `document.getElementById('mic').value === ${JSON.stringify(USB_ID)}`);
    // and back to following the system default
    await setValue('mic', 'default', 'change');
    await waitSent({ t: 'mic', id: 'default' });
    await until('system default picked again', `document.getElementById('mic').value === 'default'`);

    // tuning
    await openFold('tuning');
    await setValue('gate', -40);
    await waitSent({ t: 'set', patch: { voiceGate: -40 } });
    await until('gate echoed', `${text('gate-out')} === '-40 dB'`);
    await setValue('mouth', 120);
    await waitSent({ t: 'set', patch: { voiceMouth: 1.2 } });
    await clickIn('voice-mood');
    await waitSent({ t: 'set', patch: { voiceMood: 0 } });
    await until('voice-mood echoed', `${checked('voice-mood')} === false`);
    await setValue('voice-sense', 1.5);
    await waitSent({ t: 'set', patch: { voiceSense: 1.5 } });
    await setValue('voice-hold', 6);
    await waitSent({ t: 'set', patch: { voiceHold: 6 } });
    await clickIn('allow-angry');
    await waitSent({ t: 'set', patch: { voiceAllow: { angry: 0 } } });
    await until('angry switch follows config', `${checked('allow-angry')} === false`);
    await closeFold('tuning');

    // the manual mood list has the new moods
    const options = await page.evaluate(`[...document.getElementById('mood').options].map(o => o.value)`);
    for (const mood of ['neutral', 'happy', 'angry', 'surprised']) assert.ok(options.includes(mood), `mood list lacks ${mood}`);
    await setValue('mood', 'surprised', 'change');
    await waitSent({ t: 'set', patch: { mood: 'surprised' } });
  });

  test('a refused voice start leaves the switch on the server state', async () => {
    await clickIn('voice-on');
    await until('voice off', `${checked('voice-on')} === false`);
    mock.command('refuse on');
    await sleep(100);
    // the click does not stick: the switch is back on the server state at once
    assert.equal(await page.evaluate(`(() => { document.getElementById('voice-on').click(); return document.getElementById('voice-on').checked; })()`), false);
    await until('refusal shown', `${text('status')}.includes('voice could not start')`);
    assert.equal(await page.evaluate(checked('voice-on')), false);
    mock.command('refuse off');
    await sleep(100);
    await clickIn('voice-on');
    await until('voice on after refusal lifted', `${checked('voice-on')} === true`);
  });

  test('calibration: cancel, then steps through to saved, a weak step repeats, and reset', async () => {
    await openFold('calibration');
    // the wording: each vowel step says to hold the sound in its example word, for the whole step
    const labels = await page.evaluate(`[...document.querySelectorAll('#calib-steps li > span:first-child')].map(s => s.textContent)`);
    for (const word of ['father', 'see', 'food', 'bed', 'go']) {
      assert.ok(labels.some(l => l.includes('Hold the vowel in') && l.includes(word)), `no hold instruction for "${word}": ${labels.join(' | ')}`);
    }
    assert.ok(!labels.some(l => l.includes('Say ')), 'a step still says to say the word once');
    await clickIn('calib-start');
    await waitSent({ t: 'calibrate', op: 'start' });
    await until('calibration started', `document.querySelector('#calib-steps li.now') !== null`);
    await clickIn('calib-cancel');
    await waitSent({ t: 'calibrate', op: 'cancel' });
    assert.equal(await page.evaluate(text('calib-note')), 'Cancelling\u2026', 'cancel did not show at once');
    await until('cancel ends with the saved calibration unchanged', `${text('calib-note')}.startsWith('Cancelled')`, 5000);
    await until('no step shown after cancel', `document.querySelector('#calib-steps li.now') === null`);

    // log what the panel shows at each change: the current step and the note
    await page.evaluate(`(() => {
      window.__log = [];
      const snap = () => {
        const step = document.querySelector('#calib-steps li.now')?.dataset.key || '';
        const note = document.getElementById('calib-note').textContent;
        const last = window.__log.at(-1);
        if (!last || last.step !== step || last.note !== note) window.__log.push({ step, note });
      };
      new MutationObserver(snap).observe(document.getElementById('calibration'), { subtree: true, attributes: true, childList: true, characterData: true });
    })()`);
    // a full run, with one weak talk step that must repeat
    mock.command('weak');
    await sleep(100);
    await clickIn('calib-start');
    // after the last step the panel waits for the fit: Saving, Start off, Cancel on
    await until('saving shown after the last step', `${text('calib-note')}.startsWith('Saving')`, 8000);
    assert.equal(await page.evaluate(`document.getElementById('calib-start').disabled`), true, 'Start was enabled while saving');
    assert.equal(await page.evaluate(`document.getElementById('calib-cancel').disabled`), false, 'Cancel was disabled while saving');
    assert.equal(await page.evaluate(`document.querySelectorAll('#calib-steps li.done').length`), 7, 'steps not all done while saving');
    await until('calibration saved', `${text('calib-saved')}.includes('saved and in use')`, 8000);
    const log = await page.evaluate('window.__log');
    const steps = [];
    for (const { step } of log) if (step && steps.at(-1) !== step) steps.push(step);
    assert.equal(steps.join(' '), 'quiet talk aa ih ou ee oh', `steps seen: ${steps.join(' ')}`);
    // the weak talk step: the repeat says so, at full length, until the next step starts
    const weakAt = log.findIndex(e => e.note.includes('repeats from the start'));
    assert.ok(weakAt >= 0, 'the weak talk step did not say it repeats');
    assert.ok(log.slice(weakAt).filter(e => e.step === 'talk').every(e => e.note.includes('repeats from the start')), 'the repeat message cleared during the repeated talk step');
    const aaAt = log.findIndex(e => e.step === 'aa');
    assert.ok(log.slice(aaAt).every(e => !e.note.includes('repeats from the start')), 'the repeat message stayed after the talk step');
    assert.ok(!log.some(e => e.note.includes('Stopped before it finished')), 'a finished run was reported as stopped during the fit');
    assert.equal(await page.evaluate(`document.querySelectorAll('#calib-steps li').length`), 7);
    await until('saved note', `${text('calib-note')}.startsWith('Calibration saved')`);

    // reset straight after a save: the old "saved" note must go too, not just the saved line
    await clickIn('calib-reset');
    await waitSent({ t: 'calibrate', op: 'reset' });
    await until('reset clears the saved calibration', `${text('calib-saved')}.startsWith('No calibration saved')`);
    await sleep(50);
    assert.equal(await page.evaluate(`${text('calib-note')}.includes('Calibration saved')`), false, 'the note still says the calibration is saved after reset');

    // a failed run, with nothing saved, says so
    mock.command('calibfail on');
    await sleep(100);
    await clickIn('calib-start');
    await until('failure shown', `${text('calib-note')}.startsWith('Calibration failed')`, 8000);
    mock.command('calibfail off');
    await sleep(100);
    assert.equal(await page.evaluate(`${text('calib-saved')}.startsWith('No calibration saved')`), true, 'a failed run saved a calibration');
  });

  test('a second panel that starts calibration replaces a run that is saving', async () => {
    await openFold('calibration');
    await clickIn('calib-start');
    await until('saving', `${text('calib-note')}.startsWith('Saving')`, 8000);
    // a second panel socket starts a new run; the app sends its progress to every panel
    await page.evaluate(`(() => {
      const token = new URLSearchParams(location.search).get('token');
      const other = new WebSocket('ws://' + location.host + '/ws?token=' + token + '&role=panel');
      other.onopen = () => other.send(JSON.stringify({ t: 'calibrate', op: 'start' }));
      window.__other = other;
    })()`);
    await until('progress replaces saving', `document.querySelector('#calib-steps li.now')?.dataset.key === 'quiet' && !${text('calib-note')}.startsWith('Saving')`, 4000);
    assert.equal(await page.evaluate(`document.querySelectorAll('#calib-steps li.done').length`), 0, 'steps ticked done in a new run');
    assert.equal(await page.evaluate(`document.getElementById('calib-cancel').disabled`), false, 'Cancel unavailable in the new run');
    await clickIn('calib-cancel');
    await until('new run cancelled', `${text('calib-note')}.startsWith('Cancelled')`, 5000);
    await page.evaluate('window.__other.close()');
  });

  test('every fault has its own plain message and clears when fixed', async () => {
    // each code must show its own phrase, so a swapped message fails
    const phrases = {
      no_mic: 'No microphone was found',
      lost: 'stopped or was unplugged',
      busy: 'exclusive mode',
      denied: 'Windows will not give Atorie the microphone',
      silent: 'no sound comes in',
      model_bad: 'could not be read',
    };
    for (const [code, phrase] of Object.entries(phrases)) {
      // clear first, so the wait cannot see the previous fault's text
      mock.command('fault none');
      await until(`${code}: message cleared`, `document.getElementById('voice-fault').hidden === true`);
      mock.command(`fault ${code}`);
      await until(`${code}: its own message`, `${text('voice-fault')}.includes(${JSON.stringify(phrase)})`);
      const message = await page.evaluate(text('voice-fault'));
      assert.ok(!message.includes(code), `${code} message shows the raw code`);
      // the picker is below this box, so a fault must not point up at it
      assert.ok(!/\babove\b/.test(message), `${code} message says above, but the picker is below`);
      for (const [other, otherPhrase] of Object.entries(phrases)) {
        if (other !== code) assert.ok(!message.includes(otherPhrase), `${code} shows ${other}'s message`);
      }
    }
    mock.command('fault none');
    await until('fault message cleared', `document.getElementById('voice-fault').hidden === true`);
    assert.equal(await page.evaluate(`document.body.textContent.includes('Speakers can trigger the mouth too')`), true);
  });

  test('a source fault clears the level meter; a silent mic does not', async () => {
    await until('meter reading before faults', `${text('meter-db')}.includes('dB')`);
    mock.command('fault silent');
    await sleep(400);
    assert.equal(await page.evaluate(`${text('meter-db')}.includes('dB')`), true, 'silent cleared the meter');
    for (const code of ['no_mic', 'lost', 'busy', 'denied']) {
      mock.command(`fault ${code}`);
      await until(`${code}: no signal`, `${text('meter-db')} === 'No signal'`);
      await sleep(400); // the mock sends no level now; the old reading must not come back
      assert.equal(await page.evaluate(`${text('meter-db')} === 'No signal'`), true, `${code} shows a stale level`);
      assert.equal(await page.evaluate(`parseFloat(document.getElementById('meter-fill').style.width) === 0`), true, `${code} left the bar filled`);
      assert.equal(await page.evaluate(`document.getElementById('meter').classList.contains('speech')`), false, `${code} left speech lit`);
      mock.command('fault none');
      await until(`${code}: level back`, `${text('meter-db')}.includes('dB')`);
    }
  });

  test('basic mode says so, and moods it cannot send are switched off', async () => {
    mock.command('mode basic');
    await sleep(100);
    await clickIn('voice-on');
    await until('voice off for basic', `${checked('voice-on')} === false`);
    await clickIn('voice-on');
    await until('basic mode shown', `${text('voice-state')}.includes('basic mode')`);
    await until('emotion file hint shown', `document.getElementById('voice-mode').hidden === false`);
    const hint = await page.evaluate(`document.getElementById('voice-mode').textContent`);
    assert.ok(hint.includes('sensevoice-small.int8.onnx') && hint.includes('atorie-voice.exe') && hint.includes('README.txt'), hint);
    assert.equal(hint.includes('pack'), false, 'the hint must not mention a voice pack');
    await openFold('tuning');
    assert.equal(await page.evaluate(`document.getElementById('allow-happy').disabled`), true);
    assert.equal(await page.evaluate(`document.getElementById('allow-hype').disabled`), false);
    await closeFold('tuning');
    mock.command('mode model');
    await sleep(100);
    await clickIn('voice-on');
    await until('voice off again', `${checked('voice-on')} === false`);
    await clickIn('voice-on');
    await until('model again', `${text('voice-state')}.includes('emotion model')`);
  });

  test('reconnects by itself and comes back with the server state', async () => {
    const mics = await countSent({ t: 'mics' });
    mock.command('drop');
    await until('shows not connected', `${text('link')} === 'Not connected'`, 3000);
    assert.equal(await page.evaluate(`document.getElementById('voice-on').disabled`), true);
    await until('connected again', `${text('link')} === 'Connected'`, 5000);
    await until('voice still on after reconnect', `${checked('voice-on')} === true && ${text('voice-state')}.includes('emotion model')`);
    await until('mics asked again', `window.__sent.filter(m => m.t === 'mics').length > ${mics}`);
    // the panel is still usable at 300 px with the voice section open
    await openFold('tuning');
    await openFold('calibration');
    const wide = await page.evaluate(`(() => ({ W: innerWidth, scroll: document.documentElement.scrollWidth }))()`);
    assert.equal(wide.scroll <= wide.W, true, `${wide.scroll} px in a ${wide.W} px window`);
    await closeFold('tuning');
    await closeFold('calibration');
    assert.deepEqual(page.errors, []);
  });

  test('presets: save the outfit, change it, load brings it back, delete empties the list', async () => {
    await until('connected for presets', `${text('link')} === 'Connected'`);
    const first = await page.evaluate(`document.getElementById('wear').value`);
    const other = first === 'hoodie' ? 'shu' : 'hoodie';
    await setValue('preset-name', 'outfit');
    await clickIn('preset-save');
    await waitSent({ t: 'preset', op: 'save', name: 'outfit' });
    await until('preset listed', `document.getElementById('preset-list').value === 'outfit'`);
    await setValue('wear', other, 'change');
    await waitSent({ t: 'set', patch: { wear: other } });
    await until('outfit changed', `config.wear === ${JSON.stringify(other)} && document.getElementById('wear').value === ${JSON.stringify(other)}`);
    await clickIn('preset-load');
    await waitSent({ t: 'preset', op: 'load', name: 'outfit' });
    await until('first outfit back', `config.wear === ${JSON.stringify(first)} && document.getElementById('wear').value === ${JSON.stringify(first)}`);
    await clickIn('preset-delete');
    await waitSent({ t: 'preset', op: 'delete', name: 'outfit' });
    await until('preset list emptied', `document.getElementById('preset-list').options.length === 0`);
  });

  test('demo mode loops moods and laughter, and the screenshot is taken', async () => {
    await open(demo);
    await clickIn('voice-on');
    await until('demo laughs', `${text('now-mood')}.includes('laughing')`, 6000);
    await until('demo shows a mood', `${text('now-mood')}.startsWith('Happy')`, 4000);
    await until('meter reads', `${text('meter-db')}.includes('dB')`);
    if (process.env.ATORIE_PANEL_SHOT) {
      await closeFold('tuning');
      await closeFold('calibration');
      await page.evaluate('window.scrollTo(0, 0)');
      const height = await page.evaluate('document.documentElement.scrollHeight');
      await page.call('Emulation.setDeviceMetricsOverride', { width: WIDTH, height, deviceScaleFactor: 2, mobile: false });
      await page.evaluate('window.scrollTo(0, 0)');
      const shot = await page.call('Page.captureScreenshot', { format: 'png' });
      await writeFile(path.join(repo, 'docs/reference/panel-voice.png'), Buffer.from(shot.data, 'base64'));
      await page.call('Emulation.setDeviceMetricsOverride', { width: WIDTH, height: 900, deviceScaleFactor: 1, mobile: false });
    }
    log.push('demo ok');
    await clickIn('voice-on');
    await until('demo off', `${checked('voice-on')} === false`);
  });
});
