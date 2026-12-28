// Shared option lists for the overlay and the settings panel. Loaded before the page scripts.
// Colour defaults are the approved look: with no overrides Mope must render exactly as before.
window.MOPE_OPTIONS = {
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
window.MOPE_CHARACTER = {
  moods: ['neutral', 'happy', 'hype', 'angry', 'sad', 'surprised'],
  chooseMood({ manual = 'auto', asleep = false, voice = false, enabled = true,
    mood = 'neutral', level = 0, heat = 0 }) {
    if (manual !== 'auto') return { mood: manual, level: 1 };
    if (asleep) return { mood: 'sleep', level: 1 };
    if (voice && enabled && mood !== 'neutral' && level > 0) return { mood, level };
    return { mood: heat > .95 ? 'hype' : 'neutral', level: heat > .95 ? 1 : 0 };
  },
  blendMouth(open, weights) {
    const sizes = [[1, 1.2], [1.2, .5], [.5, .6], [1.25, .75], [.75, 1]];
    const sum = weights.reduce((a, b) => a + b, 0);
    const v = sum > 0 ? weights.map(n => n / sum) : [1, 0, 0, 0, 0];
    const amount = open ** .6;
    return { width: .19 * amount * v.reduce((n, w, i) => n + w * sizes[i][0], 0),
      height: .2 * amount * v.reduce((n, w, i) => n + w * sizes[i][1], 0),
      teeth: v[1] + v[3], tongue: v[0] + v[3] };
  },
  placeMouth(height, floor, ceiling, minimum = .06) {
    const readable = Math.min(height, minimum), space = ceiling - floor;
    const fitted = Math.max(readable, Math.min(height, space / 2));
    return { height: fitted, bottom: Math.max(floor, Math.min(-.26 - fitted, ceiling - 2 * fitted)),
      raise: Math.max(0, 2 * readable - space) };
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
