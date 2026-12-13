// ============================================================================
// LUMENFORGE ENGINE — core.js
// Framework-agnostic game core shared by the browser client and the Node
// server: fixed-timestep loop, event bus, seeded RNG, scene manager, math.
// No DOM / Node APIs here — importable anywhere.
// ============================================================================

// ----------------------------------------------------------------------------
// Math helpers
// ----------------------------------------------------------------------------
export const TAU = Math.PI * 2;
export const clamp = (v, a, b) => (v < a ? a : v > b ? b : v);
export const lerp = (a, b, t) => a + (b - a) * t;
export const dist2 = (ax, ay, bx, by) => { const dx = bx - ax, dy = by - ay; return dx * dx + dy * dy; };
export const dist = (ax, ay, bx, by) => Math.sqrt(dist2(ax, ay, bx, by));
export const angleTo = (ax, ay, bx, by) => Math.atan2(by - ay, bx - ax);
export const vlen = (x, y) => Math.hypot(x, y);
export const normalize = (x, y) => { const l = Math.hypot(x, y) || 1; return [x / l, y / l]; };

/** 4-direction face from movement (0=E,1=S,2=W,3=N) */
export function faceFromVec(x, y) {
  if (Math.abs(x) > Math.abs(y)) return x > 0 ? 0 : 2;
  return y > 0 ? 1 : 3;
}
export const FACE_ANG = [0, Math.PI / 2, Math.PI, -Math.PI / 2];

/** format seconds as m:ss */
export function fmtTime(s) { s = Math.max(0, Math.floor(s)); return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`; }
/** compact number: 1234 -> 1.2k */
export function fmtNum(n) {
  if (n >= 1e6) return (n / 1e6).toFixed(1) + 'm';
  if (n >= 1e3) return (n / 1e3).toFixed(1) + 'k';
  return String(Math.round(n));
}

// ----------------------------------------------------------------------------
// RNG — deterministic on client & server (FNV-1a string hash + mulberry32)
// ----------------------------------------------------------------------------
export function hashSeed(str) {
  let h = 0x811c9dc5;
  for (let i = 0; i < str.length; i++) { h ^= str.charCodeAt(i); h = Math.imul(h, 0x01000193); }
  return h >>> 0;
}
export function mulberry32(seed) {
  let a = seed >>> 0;
  return function () {
    a |= 0; a = (a + 0x6D2B79F5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
/** 2D value-noise from a lattice hash — deterministic, [0,1] */
export function makeValueNoise(seed) {
  const rng = mulberry32(seed);
  const P = 256, perm = new Uint8Array(P * 2);
  const base = Array.from({ length: P }, (_, i) => i);
  for (let i = P - 1; i > 0; i--) { const j = (rng() * (i + 1)) | 0; [base[i], base[j]] = [base[j], base[i]]; }
  for (let i = 0; i < P * 2; i++) perm[i] = base[i & (P - 1)];
  const lattice = (ix, iy) => {
    const h = perm[(ix + perm[iy & 255]) & 255] / 255;
    return h;
  };
  const fade = t => t * t * t * (t * (t * 6 - 15) + 10);
  return (x, y) => {
    const xi = Math.floor(x), yi = Math.floor(y);
    const xf = x - xi, yf = y - yi, u = fade(xf), v = fade(yf);
    const a = lattice(xi, yi), b = lattice(xi + 1, yi), c = lattice(xi, yi + 1), d = lattice(xi + 1, yi + 1);
    return lerp(lerp(a, b, u), lerp(c, d, u), v);
  };
}
/** fractal brownian motion (octaves of value noise), [0,1] */
export function fbm(noise, x, y, oct = 4) {
  let sum = 0, amp = 0.5, f = 1, norm = 0;
  for (let i = 0; i < oct; i++) { sum += noise(x * f, y * f) * amp; norm += amp; amp *= 0.5; f *= 2; }
  return sum / norm;
}

// ----------------------------------------------------------------------------
// Event bus
// ----------------------------------------------------------------------------
export class EventBus {
  constructor() { this.map = new Map(); }
  on(ev, fn) {
    if (!this.map.has(ev)) this.map.set(ev, []);
    this.map.get(ev).push(fn);
    return () => this.off(ev, fn);
  }
  off(ev, fn) { const l = this.map.get(ev); if (l) { const i = l.indexOf(fn); if (i >= 0) l.splice(i, 1); } }
  emit(ev, data) { const l = this.map.get(ev); if (l) for (const fn of l.slice()) { try { fn(data); } catch (e) { console.error(`[event ${ev}]`, e); } } }
  clear() { this.map.clear(); }
}

// ----------------------------------------------------------------------------
// Scene manager
// ----------------------------------------------------------------------------
export class SceneManager {
  constructor() { this.scenes = new Map(); this.current = null; }
  register(name, scene) { this.scenes.set(name, scene); return this; }
  switchTo(name, ...args) {
    if (this.current && this.current.exit) { try { this.current.exit(); } catch (e) { console.error(e); } }
    this.current = this.scenes.get(name);
    if (!this.current) throw new Error(`unknown scene: ${name}`);
    if (this.current.enter) this.current.enter(...args);
  }
}

// ----------------------------------------------------------------------------
// Fixed-timestep runner (drives logic at HZ, calls onFrame(dt, alpha) for render)
// In browsers: call runner.tick(now) from requestAnimationFrame.
// Headless (server/test): call runner.run(seconds) to fast-forward.
// ----------------------------------------------------------------------------
export class FixedLoop {
  /** @param {number} hz logic frequency  @param {function} step fn(dt) in seconds */
  constructor(hz = 20, step = null) {
    this.hz = hz; this.dt = 1 / hz;
    this.step = step;
    this.acc = 0; this.last = 0; this.time = 0; this.running = false; this.raf = 0;
    this._frame = this._frame.bind(this);
  }
  startBrowser() {
    if (this.running) return;
    this.running = true; this.last = performance.now();
    const go = () => { if (!this.running) return; this._frame(); this.raf = requestAnimationFrame(go); };
    this.raf = requestAnimationFrame(go);
  }
  _frame() {
    const now = performance.now();
    let elapsed = (now - this.last) / 1000;
    this.last = now;
    if (elapsed > 0.25) elapsed = 0.25; // spiral of death guard
    this.acc += elapsed;
    while (this.acc >= this.dt) { this._step(); this.acc -= this.dt; }
    if (this.render) this.render(this.acc / this.dt);
  }
  _step() { if (this.step) this.step(this.dt); this.time += this.dt; }
  /** headless: simulate `seconds` of game time */
  run(seconds) {
    const n = Math.round(seconds / this.dt);
    for (let i = 0; i < n; i++) this._step();
  }
  stop() { this.running = false; if (this.raf) cancelAnimationFrame(this.raf); }
}

export const nowMs = () => (typeof performance !== 'undefined' ? performance.now() : Date.now());
