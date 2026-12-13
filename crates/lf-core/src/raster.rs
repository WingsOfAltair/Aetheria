//! ============================================================================
//! LUMENFORGE ENGINE — lf-core::raster
//! Shared software rasterizer: DrawList ops -> 0xAARRGGBB framebuffer.
//! Used by every target (desktop, web) so all platforms render identically.
//! ============================================================================

use crate::{DrawList, Font, ImageStore, Op, FONT_ADV, FONT_H};

type Sc = Option<(i32, i32, i32, i32)>; // scissor rect

#[inline]
fn in_sc(x: i32, y: i32, sc: Sc) -> bool {
    match sc {
        Some((x0, y0, x1, y1)) => x >= x0 && y >= y0 && x < x1 && y < y1,
        None => true,
    }
}

#[inline]
fn put(fb: &mut [u32], w: i32, h: i32, sc: Sc, x: i32, y: i32, c: u32) {
    if x < 0 || y < 0 || x >= w || y >= h || !in_sc(x, y, sc) {
        return;
    }
    let i = (y * w + x) as usize;
    // alpha blend 0xAARRGGBB
    let a = (c >> 24) & 0xff;
    if a == 0xff {
        fb[i] = c;
        return;
    }
    let old = fb[i];
    let o = 255 - a as u32;
    let r = (((c >> 16) & 0xff) * a as u32 + ((old >> 16) & 0xff) * o) / 255;
    let g = (((c >> 8) & 0xff) * a as u32 + ((old >> 8) & 0xff) * o) / 255;
    let b = ((c & 0xff) * a as u32 + (old & 0xff) * o) / 255;
    fb[i] = (0xff << 24) | (r << 16) | (g << 8) | b;
}

/// additive blend for glows/lights (no alpha clamping fight)
#[inline]
fn add(fb: &mut [u32], w: i32, h: i32, sc: Sc, x: i32, y: i32, c: u32, a: u8) {
    if a == 0 || x < 0 || y < 0 || x >= w || y >= h || !in_sc(x, y, sc) {
        return;
    }
    let i = (y * w + x) as usize;
    let old = fb[i];
    let r = (((c >> 16) & 0xff) * a as u32 / 255 + ((old >> 16) & 0xff)).min(255);
    let g = (((c >> 8) & 0xff) * a as u32 / 255 + ((old >> 8) & 0xff)).min(255);
    let b = ((c & 0xff) * a as u32 / 255 + (old & 0xff)).min(255);
    let oa = (old >> 24) & 0xff;
    let na = (oa as u32 + a as u32 / 4).min(255);
    fb[i] = (na << 24) | (r << 16) | (g << 8) | b;
}

fn fill_rect(fb: &mut [u32], w: i32, h: i32, sc: Sc, x: i32, y: i32, rw: i32, rh: i32, c: u32) {
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + rw).min(w);
    let y1 = (y + rh).min(h);
    for py in y0..y1 {
        for px in x0..x1 {
            put(fb, w, h, sc, px, py, c);
        }
    }
}

fn rect_outline(fb: &mut [u32], w: i32, h: i32, sc: Sc, x: i32, y: i32, rw: i32, rh: i32, lw: i32, c: u32) {
    fill_rect(fb, w, h, sc, x, y, rw, lw, c);
    fill_rect(fb, w, h, sc, x, y + rh - lw, rw, lw, c);
    fill_rect(fb, w, h, sc, x, y, lw, rh, c);
    fill_rect(fb, w, h, sc, x + rw - lw, y, lw, rh, c);
}

fn fill_circle(fb: &mut [u32], w: i32, h: i32, sc: Sc, cx: i32, cy: i32, r: f32, c: u32) {
    let rr = r.ceil() as i32;
    let r2 = r * r;
    for py in (cy - rr)..=(cy + rr) {
        for px in (cx - rr)..=(cx + rr) {
            let dx = px - cx;
            let dy = py - cy;
            if (dx * dx + dy * dy) as f32 <= r2 {
                put(fb, w, h, sc, px, py, c);
            }
        }
    }
}

fn ring(fb: &mut [u32], w: i32, h: i32, sc: Sc, cx: i32, cy: i32, r: f32, lw: i32, c: u32) {
    let ro = r + lw as f32 / 2.0;
    let ri = (r - lw as f32 / 2.0).max(0.0);
    let rr = ro.ceil() as i32;
    let ro2 = ro * ro;
    let ri2 = ri * ri;
    for py in (cy - rr)..=(cy + rr) {
        for px in (cx - rr)..=(cx + rr) {
            let dx = px - cx;
            let dy = py - cy;
            let d2 = (dx * dx + dy * dy) as f32;
            if d2 <= ro2 && d2 >= ri2 {
                put(fb, w, h, sc, px, py, c);
            }
        }
    }
}

fn thick_line(fb: &mut [u32], w: i32, h: i32, sc: Sc, x1: i32, y1: i32, x2: i32, y2: i32, lw: i32, c: u32) {
    let r = (lw / 2).max(1) as f32;
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len = (dx * dx + dy * dy).max(1) as f32;
    let steps = (len / r).ceil() as i32;
    if steps <= 0 {
        fill_circle(fb, w, h, sc, x1, y1, r, c);
        return;
    }
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        fill_circle(fb, w, h, sc, x1 + (dx as f32 * t).round() as i32, y1 + (dy as f32 * t).round() as i32, r, c);
    }
}

fn fill_poly(fb: &mut [u32], w: i32, h: i32, sc: Sc, pts: &[[f32; 2]], c: u32) {
    if pts.len() < 3 {
        return;
    }
    let mut ymin = f32::MAX;
    let mut ymax = f32::MIN;
    for p in pts {
        ymin = ymin.min(p[1]);
        ymax = ymax.max(p[1]);
    }
    for py in (ymin.ceil() as i32)..=(ymax.ceil() as i32) {
        let y = py as f32 + 0.5;
        let mut xs: Vec<f32> = Vec::new();
        let n = pts.len();
        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            if a[1] <= y && b[1] > y {
                let t = (y - a[1]) / (b[1] - a[1]);
                xs.push(a[0] + t * (b[0] - a[0]));
            } else if b[1] <= y && a[1] > y {
                let t = (y - a[1]) / (b[1] - a[1]);
                xs.push(a[0] + t * (b[0] - a[0]));
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut i = 0;
        while i + 1 < xs.len() {
            let x0 = xs[i].ceil() as i32;
            let x1 = xs[i + 1].floor() as i32;
            for px in x0..=x1 {
                put(fb, w, h, sc, px, py, c);
            }
            i += 2;
        }
    }
}

fn glow(fb: &mut [u32], w: i32, h: i32, sc: Sc, cx: i32, cy: i32, r: f32, c: u32, k: f32) {
    let rr = r.ceil() as i32;
    for py in (cy - rr)..=(cy + rr) {
        for px in (cx - rr)..=(cx + rr) {
            let dx = (px - cx) as f32;
            let dy = (py - cy) as f32;
            let d = (dx * dx + dy * dy).sqrt();
            if d < r {
                let t = 1.0 - d / r;
                let a = (t * t * k * 255.0) as u8;
                add(fb, w, h, sc, px, py, c, a);
            }
        }
    }
}

fn text_op(fb: &mut [u32], w: i32, h: i32, sc: Sc, x: i32, y: i32, s: &str, scale: i32, c: u32, align: i8, font: &Font) {
    let mut ox = x;
    if align == 1 {
        ox = x - font.w(s, scale) / 2;
    }
    let mut px = ox;
    for ch in s.chars() {
        let cu = ch as u32;
        if cu >= 32 && cu <= 126 {
            for col in 0..5u32 {
                for row in 0..(FONT_H as u32) {
                    if font.px(cu as u8, col, row) {
                        fill_rect(fb, w, h, sc, px + col as i32 * scale, y + row as i32 * scale, scale, scale, c);
                    }
                }
            }
        }
        px += FONT_ADV * scale;
    }
}

fn blit_op(fb: &mut [u32], w: i32, h: i32, sc: Sc, x: i32, y: i32, idx: u32, tint: u32, a: u8, images: &ImageStore) {
    let Some((px, iw, ih)) = images.get(idx) else { return };
    for j in 0..*ih {
        for i in 0..*iw {
            let sp = px[(j * *iw + i) as usize];
            let sa = ((sp >> 24) & 0xff) as u32 * a as u32 / 255;
            if sa == 0 {
                continue;
            }
            // tint multiply on rgb
            let r = (((sp >> 16) & 0xff) as u32 * ((tint >> 16) & 0xff)) / 255;
            let g = (((sp >> 8) & 0xff) as u32 * ((tint >> 8) & 0xff)) / 255;
            let b = ((sp & 0xff) as u32 * (tint & 0xff)) / 255;
            put(fb, w, h, sc, x + i, y + j, (sa << 24) | (r << 16) | (g << 8) | b);
        }
    }
}

/// Render a full draw list onto the framebuffer (0xAARRGGBB, row-major).
pub fn rasterize(fb: &mut [u32], w: i32, h: i32, list: &DrawList, font: &Font, images: &ImageStore) {
    let sc = list.scissor;
    for op in &list.ops {
        match op {
            Op::Rect { x, y, w: rw, h: rh, c } => fill_rect(fb, w, h, sc, *x, *y, *rw, *rh, *c),
            Op::RectO { x, y, w: rw, h: rh, lw, c } => rect_outline(fb, w, h, sc, *x, *y, *rw, *rh, *lw, *c),
            Op::Circle { x, y, r, c } => fill_circle(fb, w, h, sc, *x, *y, *r, *c),
            Op::Ring { x, y, r, lw, c } => ring(fb, w, h, sc, *x, *y, *r, *lw, *c),
            Op::Line { x1, y1, x2, y2, lw, c } => thick_line(fb, w, h, sc, *x1, *y1, *x2, *y2, *lw, *c),
            Op::Poly { pts, c } => fill_poly(fb, w, h, sc, pts, *c),
            Op::Glow { x, y, r, c, k } => glow(fb, w, h, sc, *x, *y, *r, *c, *k),
            Op::Text { x, y, s, scale, c, align } => text_op(fb, w, h, sc, *x, *y, s, *scale, *c, *align, font),
            Op::Image { x, y, img, c, a } => blit_op(fb, w, h, sc, *x, *y, *img, *c, *a, images),
        }
    }
}
