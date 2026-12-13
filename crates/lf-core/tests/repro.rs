use lf_core::{rasterize, DrawList, Font, ImageStore};

#[test]
fn repro_title_render() {
    const VW: i32 = 960;
    const VH: i32 = 600;
    let mut fb = vec![0xFF10141Au32; (VW * VH) as usize];
    let mut d = DrawList::default();
    let rgba = |r: u8, g: u8, b: u8| 0xFF000000u32 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
    // mimic title(): bg rect, glows, big text
    d.rect(0, 0, VW, VH, rgba(10, 12, 22));
    d.glow(VW / 2, VH / 3, 260.0, rgba(90, 70, 160), 0.35);
    d.glow(VW / 2, VH / 3, 120.0, rgba(140, 120, 220), 0.25);
    d.textc(VW / 2, VH / 3 - 60, "A E T H E R I A", 4, rgba(225, 220, 255));
    rasterize(&mut fb, VW, VH, &d, &Font::new(), &ImageStore::new());
    let px = |x: i32, y: i32| fb[(y * VW + x) as usize];
    let bg = px(30, 500);
    let center = px(480, 200);
    // glow center should be lifted well above the background
    println!("ops={} bg={:#010x} center={:#010x}", d.len(), bg, center);
    assert!(center != bg, "glow had no effect — center pixel identical to bg");
    // find any bright (text) pixel in the title-text band y=140..170
    let mut bright = 0;
    for y in 140..170i32 {
        for x in 330i32..630 {
            if (px(x, y) & 0x00FFFFFF) > 0x808080 {
                bright += 1;
            }
        }
    }
    println!("bright text pixels in title band: {}", bright);
    assert!(bright > 100, "title text missing");
    // font sanity: 'A' must have lit pixels
    let f = Font::new();
    let mut lit = 0;
    for col in 0..5u32 {
        for row in 0..7u32 {
            if f.px(b'A', col, row) { lit += 1; }
        }
    }
    println!("'A' lit pixels: {}", lit);
    assert!(lit > 5, "font 'A' glyph empty");
}
