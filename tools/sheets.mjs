// Local-only contact sheets. One browser, one character scene, no dependencies.
import { writeFile } from 'node:fs/promises';
import path from 'node:path';
import { runShots } from './shots.mjs';

async function sheetsInPage() {
  const moods = ['neutral', 'happy', 'hype', 'angry', 'sad', 'surprised', 'laugh'];
  const shapes = ['closed', 'aa', 'ih', 'ou', 'ee', 'oh'];
  const checks = [];
  const fixed = { x: 220, y: 20, right: 1010, bottom: 650 };
  const face = { x: 390, y: 235, right: 725, bottom: 465 };
  buddy.apply({ scene: 'over', ambient: 'rest', sleepAfter: 0, mood: 'auto' });
  // Advance the real animation with the deterministic clock, drawing only the sampled frames.
  buddy.render = () => {};
  buddy.blink(false);
  function set(mood, level, wear = 'none', open = 0, shape = 'aa') {
    buddy.hush();
    buddy.apply({ wear, mood: 'auto' });
    buddy.voiceMood(mood === 'laugh' ? 'happy' : mood, level);
    if (mood === 'laugh') buddy.laugh(true, level);
    buddy.mouth(open, ['aa', 'ih', 'ou', 'ee', 'oh'].map(n => +(n === shape)));
    window.__advance(2000);
  }
  async function sample(label) {
    const p = buddy.picture(), image = new Image();
    image.src = p.image;
    await image.decode();
    checks.push({ label, ...p, image: undefined });
    return { ...p, image };
  }
  function canvas(cols, rows, w, h, title) {
    const el = document.createElement('canvas');
    el.width = cols * w; el.height = rows * h + 44;
    const ctx = el.getContext('2d');
    ctx.fillStyle = '#dddde4'; ctx.fillRect(0, 0, el.width, el.height);
    ctx.fillStyle = '#1c1733'; ctx.font = 'bold 22px sans-serif'; ctx.fillText(title, 16, 30);
    return { el, ctx, w, h };
  }
  function crop(s, image, box, x, y, w, h) {
    // All cells use the same source pixels and scale; expressions never resize the crop.
    const left = box.x, top = box.y;
    const width = Math.min(image.width, box.right) - left;
    const height = Math.min(image.height, box.bottom) - top;
    const scale = Math.min(w / width, h / height);
    s.ctx.drawImage(image, left, top, width, height, x + (w - width * scale) / 2,
      y + (h - height * scale) / 2, width * scale, height * scale);
  }
  function cell(s, p, col, row, label, dual = false) {
    const x = col * s.w, y = row * s.h + 44;
    s.ctx.fillStyle = '#1c1733'; s.ctx.font = '16px sans-serif'; s.ctx.fillText(label, x + 12, y + 23);
    if (dual) {
      crop(s, p.image, face, x + 8, y + 32, s.w - 16, 430);
      s.ctx.font = '13px sans-serif'; s.ctx.fillText('Stream · 1:1 pixels', x + 12, y + 484);
      crop(s, p.image, fixed, x + 10, y + 500, 790, 630);
    } else crop(s, p.image, fixed, x + 10, y + 32, 790, 630);
  }
  const result = {};
  const moodSheet = canvas(7, 2, 810, 1150, 'Moods · full and half intensity');
  for (const [row, level] of [1, .5].entries()) for (const [col, mood] of moods.entries()) {
    set(mood, level);
    cell(moodSheet, await sample(`${mood} ${level}`), col, row, `${mood} · ${level}`, true);
  }
  result['moods.png'] = moodSheet.el.toDataURL('image/png');
  const mouthSheet = canvas(6, 3, 810, 675, 'Mouths · blended vowel targets, then full voice at Mouth size 30, 50 and 100% (face close-ups)');
  // Extra rows under the vowel targets: the same loudest voice at three Mouth sizes.
  const sizes = [.3, .5, 1];
  mouthSheet.el.height += sizes.length * 500;
  mouthSheet.ctx.fillStyle = '#dddde4'; mouthSheet.ctx.fillRect(0, 0, mouthSheet.el.width, mouthSheet.el.height);
  mouthSheet.ctx.fillStyle = '#1c1733'; mouthSheet.ctx.font = 'bold 22px sans-serif';
  mouthSheet.ctx.fillText('Mouths · vowel targets at 100% · then the loudest voice at Mouth size 30, 50 and 100%', 16, 30);
  for (const [row, open] of [.3, .6, 1].entries()) for (const [col, shape] of shapes.entries()) {
    set('neutral', 0, 'none', shape === 'closed' ? 0 : open, shape === 'closed' ? 'aa' : shape);
    cell(mouthSheet, await sample(`${shape} ${open}`), col, row, `${shape} · open ${shape === 'closed' ? 0 : open}`);
  }
  for (const [row, size] of sizes.entries()) for (const [col, shape] of shapes.entries()) {
    buddy.apply({ voiceMouth: size });
    // the voice program sends open times Mouth size
    set('neutral', 0, 'none', shape === 'closed' ? 0 : size, shape === 'closed' ? 'aa' : shape);
    const p = await sample(`${shape} size ${size}`), x = col * 810, y = 3 * 675 + 44 + row * 500;
    mouthSheet.ctx.fillStyle = '#1c1733'; mouthSheet.ctx.font = '16px sans-serif';
    mouthSheet.ctx.fillText(`${shape} · Mouth size ${size * 100}%`, x + 12, y + 23);
    crop(mouthSheet, p.image, face, x + 8, y + 32, 794, 460);
  }
  buddy.apply({ voiceMouth: 1 });
  result['mouths.png'] = mouthSheet.el.toDataURL('image/png');
  const outfitSheet = canvas(7, 9, 810, 675, 'Moods by outfit · intensity 1');
  for (const [row, wear] of ATORIE_OPTIONS.wear.entries()) for (const [col, mood] of moods.entries()) {
    set(mood, 1, wear);
    const p = await sample(`${wear} ${mood}`);
    cell(outfitSheet, p, col, row, `${wear} · ${mood}`);
  }
  result['moods-by-outfit.png'] = outfitSheet.el.toDataURL('image/png');
  const talkingSheet = canvas(4, 2, 810, 675, 'Talking · 8 successive frames, 96 ms apart');
  set('happy', .5, 'hoodie');
  for (let i = 0; i < 8; i++) {
    const open = [0, .3, .85, .6, 0, .2, 1, 0][i];
    buddy.mouth(open, [0, 0, 0, 0, 0].map((_, j) => +(j === i % 5)));
    window.__advance(96);
    const p = await sample(`talk ${i} ${open}`);
    const x = i % 4 * 810, y = Math.floor(i / 4) * 675 + 44;
    talkingSheet.ctx.fillStyle = '#1c1733'; talkingSheet.ctx.font = '16px sans-serif';
    talkingSheet.ctx.fillText(`${i * 96} ms · open ${open}`, x + 12, y + 23);
    crop(talkingSheet, p.image, fixed, x + 10, y + 32, 790, 630);
  }
  result['talking.png'] = talkingSheet.el.toDataURL('image/png');
  // Every frame of half a second of speech, with the character about 300 px wide as on a stream.
  const stripSheet = canvas(8, 4, 360, 300, 'Talking strip · 32 successive 16 ms frames · character 300 px wide');
  const speech = [[.3, 'aa'], [.8, 'aa'], [1, 'ee'], [0, 'ee'], [.7, 'oh'], [.9, 'ou'], [.4, 'ih'], [0, 'aa']];
  set('neutral', 0);
  buddy.mouth(0, [1, 0, 0, 0, 0]);
  const body = buddy.picture().body, stream = 300 / (body.right - body.x);
  for (let i = 0; i < 32; i++) {
    const [open, shape] = speech[i >> 2];
    buddy.mouth(open, ['aa', 'ih', 'ou', 'ee', 'oh'].map(n => +(n === shape)));
    window.__advance(16);
    const p = await sample(`strip ${i} ${shape} ${open}`);
    const x = i % 8 * 360, y = Math.floor(i / 8) * 300 + 44;
    stripSheet.ctx.fillStyle = '#1c1733'; stripSheet.ctx.font = '14px sans-serif';
    stripSheet.ctx.fillText(`${(i + 1) * 16} ms · ${shape} ${open}`, x + 10, y + 18);
    const w = 340, h = 270;
    stripSheet.ctx.drawImage(p.image, (body.x + body.right - w / stream) / 2, body.y - 20, w / stream, h / stream, x + 10, y + 24, w, h);
  }
  result['talking-strip.png'] = stripSheet.el.toDataURL('image/png');
  return { images: result, checks, crops: { context: fixed, face }, pageErrors: window.__errs };
}

const outDir = process.argv[2];
if (!outDir) throw new Error('usage: node tools/sheets.mjs <outDir>');
await runShots(outDir, [{ name: 'setup', query: '?stream', capture: false }], {
  finish: async ({ evalJs }) => {
    const { images, checks, crops, pageErrors } = await evalJs(`(${sheetsInPage.toString()})()`);
    for (const [name, data] of Object.entries(images)) await writeFile(path.join(outDir, name), Buffer.from(data.split(',')[1], 'base64'));
    const summary = { pageErrors, crops, samples: checks.length, boundingBoxes: checks };
    await writeFile(path.join(outDir, 'summary.json'), JSON.stringify(summary, null, 2));
    console.log(JSON.stringify(summary));
    if (pageErrors.length) throw new Error('contact sheets contain page errors');
  },
});
