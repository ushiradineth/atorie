// Shared option lists for the overlay and the settings panel. Loaded before the page scripts.
// Colour defaults are the approved look: with no overrides Shu must render exactly as before.
window.ATORIE_OPTIONS = {
  colors: {
    skin: '#d99f78',
    hair: '#35323f',
    sweater: '#f6f0e2',
    glasses: '#1c1733',
    keyboard: '#26262d',
    keys: '#33333b',
    keyGlow: '#ff9d2e',
    mouse: '#222228',
    pad: '#494a53',
    cat: '#34303f',
    collar: '#c94f4f',
    catEyes: '#f2cf4a',
    mug: '#6f9fc0',
    desk: '#7a4a35',
    'shu.main': '#ffcc4d',
    'shu.trim': '#5a3a28',
    'hoodie.main': '#666b84',
    'hoodie.trim': '#ffb84d',
    'beanie.main': '#c9673f',
    'beanie.trim': '#b0552f',
    'nightcap.main': '#3f5f9e',
    'nightcap.trim': '#f0e8ff',
    'headset.main': '#3d4058',
    'headset.trim': '#ffb84d',
    'aviator.main': '#7b5138',
    'aviator.trim': '#e9dcc3',
    'catcap.main': '#a56a43',
    'catcap.trim': '#7f4d33',
    'lantern.main': '#8a3b52',
    'lantern.trim': '#e8b04e',
  },
  // which outfit each colour pair belongs to, for the panel
  outfitColors: {
    shu: ['shu.main', 'shu.trim'],
    hoodie: ['hoodie.main', 'hoodie.trim'],
    beanie: ['beanie.main', 'beanie.trim'],
    nightcap: ['nightcap.main', 'nightcap.trim'],
    headset: ['headset.main', 'headset.trim'],
    aviator: ['aviator.main', 'aviator.trim'],
    catcap: ['catcap.main', 'catcap.trim'],
    lantern: ['lantern.main', 'lantern.trim'],
  },
  wear: ['shu', 'none', 'hoodie', 'beanie', 'nightcap', 'headset', 'aviator', 'catcap', 'lantern'],
  mood: ['auto', 'neutral', 'happy', 'angry', 'surprised', 'sad', 'hype', 'sleep'],
  scene: ['over', 'shop', 'room', 'clean'],
  sceneLabels: { over: 'Transparent', shop: 'Workshop', room: 'Bedroom', clean: 'Plain' },
  ambient: ['rest', 'pretend'],
};

// Shared by the renderer and plain Node tests. Voice input contains derived numbers only.
window.ATORIE_CHARACTER = {
  moods: ['neutral', 'happy', 'hype', 'angry', 'sad', 'surprised'],
  chooseMood({ manual = 'auto', asleep = false, voice = false, enabled = true,
    mood = 'neutral', level = 0, heat = 0 }) {
    if (manual !== 'auto') return { mood: manual, level: 1 };
    if (asleep) return { mood: 'sleep', level: 1 };
    if (voice && enabled && mood !== 'neutral' && level > 0) return { mood, level };
    return { mood: heat > .95 ? 'hype' : 'neutral', level: heat > .95 ? 1 : 0 };
  },
  // How big the panel's Mouth size (0.3 to 2) draws the mouth, 1 at 100%.
  mouthScale(setting = 1) {
    return setting < 1 ? .22 + .78 * setting : 1 + (setting - 1) * .3;
  },
  // The talking mouth as what it adds to the resting smile (half width .075, sag .075, closed).
  // `open` drives the opening; `wide`, eased more slowly by the caller, drives width and upper line.
  blendMouth(open, weights, setting = 1, wide = open) {
    // fully open: half width, sag of the upper line, opening, teeth, tongue; for aa ih ou ee oh
    const shapes = [[.112, .03, .118, 0, 1], [.133, .045, .062, 1, 0], [.078, .02, .084, 0, .3], [.135, .042, .082, 1, .5], [.093, .02, .11, 0, .7]];
    const sum = weights.reduce((a, b) => a + b, 0);
    const v = sum > 0 ? weights.map(n => n / sum) : [1, 0, 0, 0, 0];
    const mix = k => v.reduce((n, w, i) => n + w * shapes[i][k], 0);
    const scale = window.ATORIE_CHARACTER.mouthScale(setting), spread = Math.min(1, wide ** .9 * 1.2);
    return { width: (mix(0) - .075) * scale * spread,
      sag: (mix(1) - .075) * Math.min(1, scale) * spread,
      height: mix(2) * scale * open ** .7,
      teeth: mix(3), tongue: mix(4) };
  },
  // Fits a mouth reaching from `bottom` to `top` between `floor` and `ceiling`: how far to slide it up,
  // and how much to shrink it when the room is too small. The ceiling (glasses) wins over the floor.
  placeMouth(bottom, top, floor, ceiling) {
    const height = top - bottom, space = ceiling - floor;
    if (space < height) {
      const scale = Math.max(0, space / height);
      return { scale, shift: (floor + ceiling) / 2 - scale * (bottom + top) / 2 };
    }
    return { scale: 1, shift: Math.min(Math.max(0, floor - bottom), ceiling - top) };
  },
  sliceTriangles(points, indices, left, right) {
    let bottom = Infinity, top = -Infinity;
    const include = y => { bottom = Math.min(bottom, y); top = Math.max(top, y); };
    for (let i = 0; i < indices.length; i += 3) {
      const a = indices[i] * 2, b = indices[i + 1] * 2, c = indices[i + 2] * 2;
      if (Math.max(points[a], points[b], points[c]) < left || Math.min(points[a], points[b], points[c]) > right) continue;
      for (let side = 0; side < 3; side++) {
        const p = side === 0 ? a : side === 1 ? b : c, q = side === 0 ? b : side === 1 ? c : a;
        const x = points[p], next = points[q];
        if (x >= left && x <= right) include(points[p + 1]);
        if (x === next) continue;
        if (left >= Math.min(x, next) && left <= Math.max(x, next)) include(points[p + 1] + (points[q + 1] - points[p + 1]) * (left - x) / (next - x));
        if (right >= Math.min(x, next) && right <= Math.max(x, next)) include(points[p + 1] + (points[q + 1] - points[p + 1]) * (right - x) / (next - x));
      }
    }
    return bottom === Infinity ? null : { bottom, top };
  },
};
