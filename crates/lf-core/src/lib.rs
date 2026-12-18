//! ============================================================================
//! LUMENFORGE ENGINE — lf-core
//! Framework-agnostic core shared by web (wasm32), desktop (Win32) and server:
//! math, seeded RNG + value noise, fixed timestep, color, 5x7 bitmap font,
//! and the draw-list consumed by the shared software rasterizer.
//! Zero dependencies. No platform APIs.
//! ============================================================================

pub mod json;
pub use json::*;

pub mod raster;
pub use raster::rasterize;

use std::borrow::Cow;

// ----------------------------------------------------------------------------
// Math
// ----------------------------------------------------------------------------
pub const TAU: f32 = std::f32::consts::PI * 2.0;

#[inline]
pub fn clamp(v: f32, a: f32, b: f32) -> f32 {
    if v < a { a } else if v > b { b } else { v }
}
#[inline]
pub fn clampi(v: i32, a: i32, b: i32) -> i32 {
    if v < a { a } else if v > b { b } else { v }
}
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
#[inline]
pub fn lerp_i32(a: i32, b: i32, t: f32) -> i32 {
    (lerp(a as f32, b as f32, t)).round() as i32
}
#[inline]
pub fn dist2(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    dx * dx + dy * dy
}
#[inline]
pub fn dist(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    dist2(ax, ay, bx, by).sqrt()
}
#[inline]
pub fn angle_to(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    (by - ay).atan2(bx - ax)
}
#[inline]
pub fn vlen(x: f32, y: f32) -> f32 {
    x.hypot(y)
}
#[inline]
pub fn normalize(x: f32, y: f32) -> (f32, f32) {
    let l = x.hypot(y);
    if l < 1e-6 {
        (0.0, 0.0)
    } else {
        (x / l, y / l)
    }
}
/// facing angle in radians from a movement vector
pub fn face_from_vec(x: f32, y: f32) -> f32 {
    y.atan2(x)
}
/// 4-direction face from a movement vector (0=E, 1=S, 2=W, 3=N)
pub fn face4_from_vec(x: f32, y: f32) -> u8 {
    if x.abs() > y.abs() {
        if x > 0.0 { 0 } else { 2 }
    } else if y > 0.0 {
        1
    } else {
        3
    }
}
/// FNV-1a 32-bit string hash
pub fn fnv1a(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in s.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}
pub const FACE_ANG: [f32; 4] = [0.0, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, -std::f32::consts::FRAC_PI_2];

pub fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as i64;
    format!("{}:{:02}", s / 60, s % 60)
}
pub fn fmt_time3(s: f64) -> String {
    let s = s.max(0.0) as i64;
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    }
}
/// compact: 1234 -> 1.2k
pub fn fmt_num(n: f32) -> String {
    if n >= 1_000_000.0 {
        format!("{:.1}m", n / 1_000_000.0)
    } else if n >= 1_000.0 {
        format!("{:.1}k", n / 1_000.0)
    } else {
        format!("{}", n.round() as i32)
    }
}
/// fixed-point to string without allocations beyond the buffer
pub fn fx1(v: f32) -> String {
    let i = v.round() as i32;
    if (v - i as f32).abs() < 0.05 {
        format!("{}", i)
    } else {
        format!("{:.1}", v)
    }
}

// ----------------------------------------------------------------------------
// RNG (deterministic across client/server) — FNV-1a + mulberry32
// ----------------------------------------------------------------------------
pub struct Rng {
    a: u32,
}
impl Rng {
    pub fn new(seed: u32) -> Self {
        Rng { a: seed }
    }
    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        self.a = self.a.wrapping_add(0x6D2B79F5);
        let t = self.a;
        let t2 = (t ^ (t >> 15)).wrapping_mul(t | 1);
        let t3 = t2 ^ t2.wrapping_add((t2 ^ (t2 >> 7)).wrapping_mul(t2 | 61));
        t3 ^ (t3 >> 14)
    }
    #[inline]
    pub fn f32(&mut self) -> f32 {
        self.next_u32() as f32 / 4294967296.0
    }
    /// integer in [a, b)
    pub fn range(&mut self, a: u32, b: u32) -> u32 {
        if b <= a {
            return a;
        }
        a + self.next_u32() % (b - a)
    }
    /// float in [0, 1)
    pub fn chance(&mut self, p: f32) -> bool {
        self.f32() < p
    }
    pub fn pick<T: Clone>(&mut self, v: &[T]) -> T {
        v[self.range(0, v.len() as u32) as usize].clone()
    }
}
impl std::fmt::Debug for Rng {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Rng({:x})", self.a)
    }
}

// ----------------------------------------------------------------------------
// Value noise (deterministic lattice noise for map gen)
// ----------------------------------------------------------------------------
pub struct ValueNoise {
    perm: [u8; 512],
}
impl ValueNoise {
    pub fn new(seed: u32) -> Self {
        let mut rng = Rng::new(seed);
        let mut p = [0u8; 256];
        for i in 0..256 {
            p[i] = i as u8;
        }
        for i in (1..256).rev() {
            let j = rng.range(0, (i + 1) as u32) as usize;
            p.swap(i, j);
        }
        let mut perm = [0u8; 512];
        for i in 0..512 {
            perm[i] = p[i & 255];
        }
        ValueNoise { perm }
    }
    fn lattice(&self, ix: i32, iy: i32) -> f32 {
        let ix = (ix & 255) as usize;
        let iy = (iy & 255) as usize;
        self.perm[(ix + self.perm[iy] as usize) & 255] as f32 / 255.0
    }
    /// sample in [0,1]
    pub fn get(&self, x: f32, y: f32) -> f32 {
        let xi = x.floor() as i32;
        let yi = y.floor() as i32;
        let xf = x - xi as f32;
        let yf = y - yi as f32;
        let u = xf * xf * xf * (xf * (xf * 6.0 - 15.0) + 10.0);
        let v = yf * yf * yf * (yf * (yf * 6.0 - 15.0) + 10.0);
        let a = self.lattice(xi, yi);
        let b = self.lattice(xi + 1, yi);
        let c = self.lattice(xi, yi + 1);
        let d = self.lattice(xi + 1, yi + 1);
        lerp(lerp(a, b, u), lerp(c, d, u), v)
    }
}
/// fractal Brownian motion, [0,1]
pub fn fbm(n: &ValueNoise, x: f32, y: f32, oct: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut f = 1.0;
    let mut norm = 0.0;
    for _ in 0..oct {
        sum += n.get(x * f, y * f) * amp;
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    sum / norm
}

// ----------------------------------------------------------------------------
// Color (packed RGBA u32, 0xAARRGGBB — R in byte 2, B in byte 0)
// ----------------------------------------------------------------------------
/// Pixel words are 0xAARRGGBB everywhere: R in byte 2, B in byte 0 — the
/// little-endian memory bytes are [B,G,R,A], what a 32bpp BI_RGB DIB wants
/// (desktop StretchDIBits) and what aetheria.js's blit swaps into canvas
/// ImageData order. The rasterizer blends lane-wise, so it is convention-
/// agnostic; the packer/accessors/raw literals define the convention.
#[inline]
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}
#[inline]
pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    rgba(r, g, b, 255)
}
#[inline]
pub fn with_alpha(c: u32, a: u8) -> u32 {
    (c & 0x00FFFFFF) | ((a as u32) << 24)
}
#[inline]
pub fn c_r(c: u32) -> u8 { ((c >> 16) & 0xFF) as u8 }
#[inline]
pub fn c_g(c: u32) -> u8 { ((c >> 8) & 0xFF) as u8 }
#[inline]
pub fn c_b(c: u32) -> u8 { (c & 0xFF) as u8 }
#[inline]
pub fn c_a(c: u32) -> u8 { ((c >> 24) & 0xFF) as u8 }
#[inline]
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    rgba(
        (c_r(a) as f32 * (1.0 - t) + c_r(b) as f32 * t).round() as u8,
        (c_g(a) as f32 * (1.0 - t) + c_g(b) as f32 * t).round() as u8,
        (c_b(a) as f32 * (1.0 - t) + c_b(b) as f32 * t).round() as u8,
        (c_a(a) as f32 * (1.0 - t) + c_a(b) as f32 * t).round() as u8,
    )
}

// Palette
pub const WHITE: u32 = rgb(235, 238, 245);
pub const CREAM: u32 = rgb(222, 214, 190);
pub const GRAY: u32 = rgb(128, 134, 148);
pub const DIM: u32 = rgb(105, 112, 130);
pub const FAINT: u32 = rgb(70, 76, 94);
pub const GOLD: u32 = rgb(232, 193, 90);
pub const DGOLD: u32 = rgb(150, 116, 48);
pub const RED: u32 = rgb(224, 85, 85);
pub const DRED: u32 = rgb(140, 50, 55);
pub const GREEN: u32 = rgb(94, 194, 106);
pub const DGREEN: u32 = rgb(46, 120, 60);
pub const BLUE: u32 = rgb(90, 157, 224);
pub const DBLUE: u32 = rgb(48, 92, 150);
pub const PURPLE: u32 = rgb(169, 111, 224);
pub const DPURPLE: u32 = rgb(100, 60, 150);
pub const ORANGE: u32 = rgb(240, 150, 70);
pub const PINK: u32 = rgb(240, 110, 160);
pub const BROWN: u32 = rgb(140, 100, 66);
pub const DBROWN: u32 = rgb(90, 64, 42);
pub const TEAL: u32 = rgb(90, 200, 190);
pub const BLACK: u32 = rgb(10, 12, 18);
pub const PANEL: u32 = rgb(22, 27, 40);
pub const PANEL2: u32 = rgb(31, 38, 56);
pub const LINE: u32 = rgb(52, 64, 92);
pub const SKY: u32 = rgb(120, 170, 220);
pub const WOOD: u32 = rgb(150, 110, 70);
pub const STONE: u32 = rgb(150, 152, 158);
pub const HPRED: u32 = rgb(200, 60, 60);
pub const MPBLUE: u32 = rgb(70, 130, 220);
pub const XPGOLD: u32 = rgb(240, 200, 90);

// rarity colors
pub const RARITY_COLORS: [u32; 5] = [GRAY, BLUE, PURPLE, ORANGE, GOLD]; // common magic rare epic legendary
pub fn rarity_color(r: u32) -> u32 {
    RARITY_COLORS[(r.min(4)) as usize]
}
// Knight-Online style enchant glow tiers: +1..+10
pub fn enchant_color(lv: u32) -> u32 {
    match lv {
        0 => WHITE,
        1..=2 => rgb(255, 255, 255), // faint white
        3..=4 => GREEN,
        5..=6 => BLUE,
        7..=8 => PURPLE,
        9..=10 => PINK,
        _ => GOLD,
    }
}
pub fn enchant_glow_radius(lv: u32) -> f32 {
    10.0 + lv as f32 * 3.5
}

// ----------------------------------------------------------------------------
// Fixed timestep accumulator
// ----------------------------------------------------------------------------
pub struct FixedStep {
    pub dt: f32,
    pub acc: f32,
    pub time: f32,
}
impl FixedStep {
    pub fn new(hz: u32) -> Self {
        FixedStep { dt: 1.0 / hz as f32, acc: 0.0, time: 0.0 }
    }
    /// feed real elapsed seconds; returns number of logic steps to run
    pub fn advance(&mut self, elapsed: f32) -> u32 {
        let e = elapsed.min(0.25);
        self.acc += e;
        let n = (self.acc / self.dt) as u32;
        if n > 0 {
            self.acc -= (n as f32) * self.dt;
            self.time += (n as f32) * self.dt;
        }
        n
    }
    /// headless: simulate `seconds`
    pub fn run(&mut self, seconds: f32) -> u32 {
        let n = (seconds / self.dt).round() as u32;
        self.time += seconds;
        n
    }
    pub fn alpha(&self) -> f32 {
        (self.acc / self.dt).clamp(0.0, 1.0)
    }
}

// ----------------------------------------------------------------------------
// 5x7 bitmap font. Glyphs stored as ASCII art: 7 rows of 5 chars per glyph,
// in order of ASCII 0x20..0x7E. Lines starting with '@' are markers (skipped).
// ----------------------------------------------------------------------------
pub const FONT_W: i32 = 5;
pub const FONT_H: i32 = 7;
pub const FONT_ADV: i32 = 6;

const FONT_ASCII: &str = r#"
@space
.....
.....
.....
.....
.....
.....
.....
@!
.##..
.##..
.##..
.##..
.##..
.....
.##..
@"
.#.#.
.#.#.
.#.#.
.....
.....
.....
.....
@#
.#.#.
.#.#.
#####
.#.#.
#####
.#.#.
.#.#.
@$
.###.
#..#.
.##..
.##..
#..#.
.###.
.....
@%
##.##
##..#
..##.
.##..
#..##
##.##
.....
@&
.##..
##.##
##.##
.##..
##.##
##.##
.###.
@'
.#...
.#...
.#...
.....
.....
.....
.....
@(
...##
..##.
.##..
.##..
.##..
..##.
...##
@)
##...
.##..
..##.
..##.
..##.
.##..
##...
@*
.....
.#.#.
.###.
#####
.###.
.#.#.
.....
@+
.....
.##..
.##..
#####
.##..
.##..
.....
@,
.....
.....
.....
.....
##...
##...
.##..
@-
.....
.....
.....
#####
.....
.....
.....
@.
.....
.....
.....
.....
.##..
.##..
.....
@/
....#
...##
..##.
.##..
.##..
##...
#....
@0
.###.
##..#
#...#
#...#
#...#
##..#
.###.
@1
..#..
.##..
..#..
..#..
..#..
..#..
.###.
@2
.###.
##..#
....#
...#.
..#..
.#...
#####
@3
.###.
##..#
....#
.###.
....#
##..#
.###.
@4
...#.
..##.
.#.#.
#..#.
#####
...#.
...#.
@5
#####
##...
###..
....#
....#
##..#
.###.
@6
..##.
.#...
#....
####.
#...#
#...#
.###.
@7
#####
....#
...#.
..#..
..#..
.#...
.#...
@8
.###.
#...#
#...#
.###.
#...#
#...#
.###.
@9
.###.
#...#
#...#
.####
....#
..#..
.##..
@:
.....
.##..
.....
.##..
.....
.##..
.....
@;
.....
.....
.##..
.....
.##..
..##.
.....
@<
...#.
..#..
.#...
#....
.#...
..#..
...#.
@=
.....
.....
#####
.....
#####
.....
.....
@>
.#...
..#..
...#.
....#
...#.
..#..
.#...
@?
.###.
##..#
....#
...#.
..#..
.....
..#..
@@
.###.
#..##
#.###
#.#.#
#..##
#....
.###.
@A
.###.
#...#
#...#
#####
#...#
#...#
#...#
@B
####.
#...#
#...#
####.
#...#
#...#
####.
@C
.###.
#...#
#....
#....
#....
#...#
.###.
@D
###..
#..#.
#...#
#...#
#...#
#..#.
###..
@E
#####
#....
#....
####.
#....
#....
#####
@F
#####
#....
#....
####.
#....
#....
#....
@G
.###.
#...#
#....
#.###
#...#
#...#
.###.
@H
#...#
#...#
#...#
#####
#...#
#...#
#...#
@I
.###.
..#..
..#..
..#..
..#..
..#..
.###.
@J
.####
...#.
...#.
...#.
#..#.
#..#.
.##..
@K
#...#
#..#.
#.#..
##...
#.#..
#..#.
#...#
@L
#....
#....
#....
#....
#....
#....
#####
@M
#...#
##.##
#.#.#
#.#.#
#...#
#...#
#...#
@N
#...#
##..#
#.#.#
#..##
#...#
#...#
#...#
@O
.###.
#...#
#...#
#...#
#...#
#...#
.###.
@P
####.
#...#
#...#
####.
#....
#....
#....
@Q
.###.
#...#
#...#
#...#
#...#
#..#.
.##.#
@R
####.
#...#
#...#
####.
.#...
#..#.
#...#
@S
.###.
##..#
#....
.###.
....#
##..#
.###.
@T
#####
..#..
..#..
..#..
..#..
..#..
..#..
@U
#...#
#...#
#...#
#...#
#...#
#...#
.###.
@V
#...#
#...#
#...#
#...#
#...#
.#.#.
..#..
@W
#...#
#...#
#...#
#.#.#
#.#.#
##.##
#...#
@X
#...#
#...#
.#.#.
..#..
.#.#.
#...#
#...#
@Y
#...#
#...#
.#.#.
..#..
..#..
..#..
..#..
@Z
#####
....#
...#.
..#..
.#...
#....
#####
@[
.##..
#....
#....
#....
#....
#....
.##..
@\\
#....
.#...
..#..
..#..
...#.
....#
.....
@]
.##..
....#
....#
....#
....#
....#
.##..
@^
..#..
.#.#.
#...#
.....
.....
.....
.....
@_
.....
.....
.....
.....
.....
.....
#####
@`
.#...
..#..
.....
.....
.....
.....
.....
@a
.....
.....
.###.
....#
.####
#...#
.####
@b
#....
#....
#.###
#..#.
#..#.
#..#.
.###.
@c
.....
.....
.###.
#....
#....
#...#
.###.
@d
....#
....#
.####
#..#.
#..#.
#..#.
.####
@e
.....
.....
.###.
#...#
#####
#....
.###.
@f
..###
.#..#
..#..
.###.
..#..
..#..
..#..
@g
.....
.....
.####
#...#
.####
....#
.###.
@h
#....
#....
#.###
#..#.
#..#.
#..#.
#..#.
@i
..#..
.....
.##..
..#..
..#..
..#..
.###.
@j
..#..
.....
..##.
...#.
...#.
#..#.
.##..
@k
#....
#....
#..#.
#.#..
##...
.#...
#..#.
@l
.##..
..#..
..#..
..#..
..#..
..#..
.###.
@m
#.#.#
#.#.#
#.#.#
#.#.#
#.#.#
#.#.#
#.#.#
@n
.....
.....
#.###
#..#.
#..#.
#..#.
#..#.
@o
.....
.....
.###.
#...#
#...#
#...#
.###.
@p
.....
.....
#.###
#..#.
#.###
#....
#....
@q
.....
.....
.####
#..#.
.####
....#
....#
@r
.....
.....
#.#..
##...
#....
#....
#....
@s
.....
.....
.###.
#....
.###.
....#
.###.
@t
..#..
..#..
.###.
..#..
..#..
..##.
...#.
@u
.....
.....
#...#
#...#
#...#
#..##
.###.
@v
.....
.....
#...#
#...#
#...#
.#.#.
..#..
@w
.....
.....
#...#
#...#
#.#.#
##.##
#...#
@x
.....
.....
#...#
.#.#.
..#..
.#.#.
#...#
@y
.....
.....
#...#
#...#
.####
....#
.###.
@z
.....
.....
#####
...#.
..#..
.#...
#####
@{
..##.
.#...
.#...
##...
.#...
.#...
..##.
@|
..#..
..#..
..#..
..#..
..#..
..#..
..#..
@}
.##..
...#.
...#.
..#..
...#.
...#.
.##..
@~
.....
.....
.##..
##.#.
.#.#.
..##.
.....
"#;

pub struct Font {
    /// glyphs[0..95]: each u64 packs 7 rows of 5-bit masks (bit0 = leftmost, row r at bits r*5..r*5+4)
    pub glyphs: [u64; 95],
}
impl Font {
    pub fn new() -> Self {
        let mut g = [0u64; 95];
        let mut gi = 0usize;
        let mut rows = [0u32; 7];
        let mut count = 0usize;
        let mut started = false;
        for line in FONT_ASCII.lines() {
            let line = line.trim_end();
            if line.starts_with('@') {
                // marker starts a new glyph: save the one we just collected
                if started {
                    g[gi] = pack(&rows, count);
                    gi += 1;
                }
                rows = [0u32; 7];
                count = 0;
                started = true;
                continue;
            }
            if line.is_empty() {
                continue;
            }
            if count < 7 && gi < 95 {
                let mut mask = 0u32;
                for (i, b) in line.bytes().take(5).enumerate() {
                    if b == b'#' {
                        mask |= 1 << i;
                    }
                }
                rows[count] = mask;
                count += 1;
            }
        }
        // last glyph has no trailing marker
        if started && gi < 95 {
            g[gi] = pack(&rows, count);
        }
        Font { glyphs: g }
    }
    /// is the pixel set for char c (ascii 32..126), col 0..5, row 0..7
    #[inline]
    pub fn px(&self, c: u8, col: u32, row: u32) -> bool {
        if c < 32 || c > 126 {
            return false;
        }
        let v = self.glyphs[(c - 32) as usize];
        let bit = row * 5 + col;
        if bit >= 35 {
            return false;
        }
        (v >> bit) & 1 == 1
    }
    /// text size in px at given scale
    pub fn size(&self, s: &str, scale: i32) -> (i32, i32) {
        (s.chars().count() as i32 * FONT_ADV * scale - scale, FONT_H * scale)
    }
    pub fn w(&self, s: &str, scale: i32) -> i32 {
        self.size(s, scale).0
    }
    pub fn h(&self, scale: i32) -> i32 {
        FONT_H * scale
    }
}
fn pack(rows: &[u32; 7], count: usize) -> u64 {
    let mut v = 0u64;
    for r in 0..count.min(7) {
        v |= (rows[r] as u64) << (r * 5);
    }
    v
}

// ----------------------------------------------------------------------------
// Draw list — immediate-mode vector ops consumed by the shared rasterizer
// ----------------------------------------------------------------------------
pub enum Op<'a> {
    Rect { x: i32, y: i32, w: i32, h: i32, c: u32 },
    RectO { x: i32, y: i32, w: i32, h: i32, lw: i32, c: u32 },
    Circle { x: i32, y: i32, r: f32, c: u32 },
    Ring { x: i32, y: i32, r: f32, lw: i32, c: u32 },
    Line { x1: i32, y1: i32, x2: i32, y2: i32, lw: i32, c: u32 },
    Poly { pts: &'a [[f32; 2]], c: u32 },
    /// additive soft radial glow (enchant auras, lights)
    Glow { x: i32, y: i32, r: f32, c: u32, k: f32 },
    /// text: Cow so callers may pass any &str (incl. format! temporaries)
    Text { x: i32, y: i32, s: Cow<'a, str>, scale: i32, c: u32, align: i8 },
    /// blit a precomputed RGBA8 image from the image store
    Image { x: i32, y: i32, img: u32, c: u32, a: u8 },
}

pub struct DrawList<'a> {
    pub ops: Vec<Op<'a>>,
    pub scissor: Option<(i32, i32, i32, i32)>,
}

impl<'a> Default for DrawList<'a> {
    fn default() -> Self {
        DrawList { ops: Vec::with_capacity(4096), scissor: None }
    }
}
impl<'a> DrawList<'a> {
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        if w > 0 && h > 0 {
            self.ops.push(Op::Rect { x, y, w, h, c });
        }
    }
    pub fn recto(&mut self, x: i32, y: i32, w: i32, h: i32, lw: i32, c: u32) {
        if w > 0 && h > 0 {
            self.ops.push(Op::RectO { x, y, w, h, lw, c });
        }
    }
    pub fn circle(&mut self, x: i32, y: i32, r: f32, c: u32) {
        if r > 0.5 {
            self.ops.push(Op::Circle { x, y, r, c });
        }
    }
    pub fn ring(&mut self, x: i32, y: i32, r: f32, lw: i32, c: u32) {
        if r > 0.5 {
            self.ops.push(Op::Ring { x, y, r, lw, c });
        }
    }
    pub fn line(&mut self, x1: i32, y1: i32, x2: i32, y2: i32, lw: i32, c: u32) {
        self.ops.push(Op::Line { x1, y1, x2, y2, lw, c });
    }
    pub fn poly(&mut self, pts: &'a [[f32; 2]], c: u32) {
        if pts.len() >= 3 {
            self.ops.push(Op::Poly { pts, c });
        }
    }
    pub fn glow(&mut self, x: i32, y: i32, r: f32, c: u32, k: f32) {
        if r > 1.0 {
            self.ops.push(Op::Glow { x, y, r, c, k });
        }
    }
    /// text (accepts any &str; cloned into the list so temporaries are safe)
    pub fn text(&mut self, x: i32, y: i32, s: &str, scale: i32, c: u32) {
        self.text_at(x, y, s, scale, c, 0);
    }
    pub fn text_at(&mut self, x: i32, y: i32, s: &str, scale: i32, c: u32, align: i8) {
        if !s.is_empty() {
            self.ops.push(Op::Text { x, y, s: Cow::Owned(s.to_string()), scale, c, align });
        }
    }
    /// center-aligned text helper
    pub fn text_cx(&mut self, cx: i32, y: i32, s: &str, scale: i32, c: u32, font: &Font) {
        self.text_at(cx, y, s, scale, c, 1);
        let _ = font;
    }
    pub fn image(&mut self, x: i32, y: i32, img: u32, tint: u32, a: u8) {
        self.ops.push(Op::Image { x, y, img, c: tint, a });
    }
    pub fn set_scissor(&mut self, r: Option<(i32, i32, i32, i32)>) {
        self.scissor = r;
    }
    /// center-aligned text helper (no font arg needed)
    pub fn textc(&mut self, x: i32, y: i32, s: &str, scale: i32, c: u32) {
        self.text_at(x, y, s, scale, c, 1);
    }
    pub fn clear(&mut self) {
        self.ops.clear();
        self.scissor = None;
    }
    pub fn len(&self) -> usize {
        self.ops.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

// ----------------------------------------------------------------------------
// Image store (precomputed RGBA8 buffers: glow sprites, minimaps, icons)
// ----------------------------------------------------------------------------
pub struct ImageStore {
    pub imgs: Vec<(Vec<u32>, i32, i32)>,
}
impl Default for ImageStore {
    fn default() -> Self {
        ImageStore { imgs: Vec::new() }
    }
}
impl ImageStore {
    pub fn new() -> Self {
        ImageStore::default()
    }
    pub fn add(&mut self, w: i32, h: i32) -> u32 {
        self.imgs.push((vec![0u32; (w * h) as usize], w, h));
        (self.imgs.len() - 1) as u32
    }
    pub fn fill(&mut self, idx: u32, c: u32) {
        if let Some((px, _, _)) = self.imgs.get_mut(idx as usize) {
            for p in px.iter_mut() {
                *p = c;
            }
        }
    }
    pub fn get(&self, idx: u32) -> Option<&(Vec<u32>, i32, i32)> {
        self.imgs.get(idx as usize)
    }
    /// precomputed radial glow sprite (white, intensity falls off); tint at draw time
    pub fn radial(&mut self, size: i32) -> u32 {
        let idx = self.add(size, size);
        let c = size as f32 / 2.0;
        let i = idx as usize;
        let (w, h) = (self.imgs[i].1, self.imgs[i].2);
        let px = &mut self.imgs[i].0;
        for y in 0..h {
            for x in 0..w {
                let d = (((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt() / c).clamp(0.0, 1.0);
                let a = ((1.0 - d).powi(2) * 255.0) as u8;
                px[(y * w + x) as usize] = rgba(255, 255, 255, a);
            }
        }
        idx
    }
}

// ----------------------------------------------------------------------------
// Small utilities
// ----------------------------------------------------------------------------
/// case-insensitive starts_with
pub fn ci_starts(s: &str, p: &str) -> bool {
    s.len() >= p.len() && s[..p.len()].eq_ignore_ascii_case(p)
}
/// sanitize player name: trim, max len, no control chars
pub fn sanitize_name(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}
/// simple key for input state
pub const KEY_NONE: u32 = 0;

#[cfg(test)]
mod font_tests {
    use super::*;

    #[test]
    fn font_parses_all_glyphs() {
        let f = Font::new();
        // space (0x20) is blank
        assert_eq!(f.glyphs[0], 0);
        // every other printable must have at least one lit pixel
        let nonblank = f.glyphs[1..].iter().filter(|&&v| v != 0).count();
        assert!(nonblank >= 90, "only {nonblank}/94 non-blank glyphs parsed");
        // 'A' sanity: a real amount of pixels
        let a = f.glyphs[65 - 32];
        let lit = (0..35).filter(|&b| (a >> b) & 1 == 1).count();
        assert!(lit > 10 && lit < 30, "'A' has {lit} lit px");
        // px() agrees with the packed bits
        assert!(f.px(65, 2, 0), "'A' top-center px should be lit");
    }

    #[test]
    fn text_op_draws_pixels() {
        let f = Font::new();
        let mut fb = vec![0u32; 64 * 32];
        let mut d = DrawList::default();
        d.text(2, 2, "ABC", 1, 0xFFFFFFFF);
        crate::raster::rasterize(&mut fb, 64, 32, &d, &f, &ImageStore::new());
        let lit = fb.iter().filter(|&&v| v != 0).count();
        assert!(lit >= 50, "text drew {lit} px, expected >= 50");
    }
}

#[cfg(test)]
mod color_tests {
    use super::*;

    /// the framebuffer convention: 0xAARRGGBB — R in byte 2, B in byte 0.
    /// Both presentation paths (desktop StretchDIBits, the web blit) read
    /// little-endian memory bytes [B,G,R,A]; a packer that puts R in the low
    /// byte R/B-swaps every color on screen.
    #[test]
    fn rgba_packs_argb_and_accessors_agree() {
        assert_eq!(rgba(0x12, 0x34, 0x56, 0xFF), 0xFF123456);
        assert_eq!(rgb(0x12, 0x34, 0x56), 0xFF123456);
        assert_eq!(c_r(0xFF123456), 0x12);
        assert_eq!(c_g(0xFF123456), 0x34);
        assert_eq!(c_b(0xFF123456), 0x56);
        assert_eq!(c_a(0xFF123456), 0xFF);
    }

    /// an opaque rect lands its word verbatim in the framebuffer: 0xAARRGGBB
    #[test]
    fn rect_fill_stores_argb_words() {
        let mut fb = vec![0u32; 64 * 32];
        let mut d = DrawList::default();
        d.rect(4, 4, 8, 8, rgba(200, 50, 40, 255));
        crate::raster::rasterize(&mut fb, 64, 32, &d, &Font::new(), &ImageStore::new());
        assert_eq!(fb[5 * 64 + 5], 0xFFC83228);
    }
}
