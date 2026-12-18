//! ============================================================================
//! LEVEL EDITOR — in-game overlay (GM only).
//! Shared between the WASM and desktop targets: pure immediate-mode UI logic +
//! draw-list rendering. The host (app) feeds it mouse/keys each frame and
//! drains `pending` actions into the sim (local on desktop, over the wire on
//! web). Edits are applied to a live `&mut Map` for instant preview AND queued
//! as authoritative `Action`s — the server (same code) validates GM and
//! persists the delta to SQLite (level.rs).
//!
//! What you see is exactly what gets stored: paint strokes expand to one
//! Action per tile; the server re-applies them onto the same pristine-derived
//! map, so preview and persisted state never drift.
//! ============================================================================
use lf_core::{DrawList, Font, rgba};
use lf_world::Map;

use crate::sim::Action;

pub const EDITOR_TW: i32 = 176; // toolbar width
pub const ZONE_COUNT: u32 = 17; // 1 overworld + 4 dungeons x 4 floors

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,   // 1 — pan the view
    Paint,    // 2 — paint biome + deco
    Erase,    // 3 — reset tile to (brush biome, open)
    SolidOn,  // 4 — raise walls / terrain
    Deco,     // 5 — paint decorations only
    Node,     // 6 — place resource node
    NodeRemove, // 7 — remove node at cursor
    Portal,   // 8 — place/move portal
    Camp,     // 9 — move save camp (zone 0)
}
pub const TOOLS: [Tool; 9] = [
    Tool::Select, Tool::Paint, Tool::Erase, Tool::SolidOn, Tool::Deco,
    Tool::Node, Tool::NodeRemove, Tool::Portal, Tool::Camp,
];
pub const TOOL_KEYS: [char; 9] = ['1', '2', '3', '4', '5', '6', '7', '8', '9'];
pub const TOOL_NAMES: [&str; 9] = [
    "Select / Pan", "Paint", "Erase", "Wall (solid)", "Decorate",
    "Place Node", "Remove Node", "Portal", "Save Camp",
];

pub const BIOME_NAMES: [&str; 12] = [
    "Grass", "Forest", "Desert", "Snow", "Swamp", "Water",
    "Road", "Plaza", "Courtyard", "Stone", "Arena", "Indoor",
];
pub const DECO_NAMES: [&str; 25] = [
    "none", "Tree", "Tree2", "Rock", "Cactus", "Snowbush", "Reed", "Flower", "Bush", "Fence",
    "Roof (red)", "Roof (blue)", "Roof (brown)", "Wall", "Door", "Castle Wall", "Castle Tower",
    "Well", "Sign", "Campfire", "Save Crystal", "Pillar", "Tent", "Altar", "Flagpole",
];
pub const DECO_CH: [&str; 25] = [
    "", "t", "t", "r", "c", "s", "e", "f", "u", "n", "w", "w", "w", "W", "d", "x", "X", "o",
    "!", "%", "*", "|", "^", "+", ">",
];
pub const NODE_NAMES: [&str; 6] = ["Wood", "Stone", "Iron", "Herb", "Slime", "Gem"];

#[derive(Clone, Copy)]
pub struct Brush {
    pub biome: u8,
    pub deco: u8,
    pub node_ty: u8,
    pub portal_target: u32,
}
impl Default for Brush {
    fn default() -> Self {
        Brush { biome: 0, deco: 0, node_ty: 0, portal_target: 0 }
    }
}

pub struct EditorState {
    pub open: bool,
    pub tool: Tool,
    pub brush: Brush,
    pub radius: u32,         // paint radius (0 = 1 tile .. 3)
    pub zone: u32,           // zone being edited (0..16)
    pub active_zone: u32,    // GM's current zone (set by host; advisory)
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: i32,           // px per tile, 3..16
    pub mouse_x: i32,
    pub mouse_y: i32,
    pub cursor: Option<(i32, i32)>,
    pub show_grid: bool,
    pub status: String,
    pub status_t: f32,
    pub status_c: u32,
    pub pending: Vec<Action>, // drained by host each frame
    was_left: bool,
    was_right: bool,
    last_paint: Option<(i32, i32)>,
}

impl Default for EditorState {
    fn default() -> Self {
        EditorState {
            open: false,
            tool: Tool::Paint,
            brush: Brush::default(),
            radius: 0,
            zone: 0,
            active_zone: 0,
            pan_x: 80.0,
            pan_y: 60.0,
            zoom: 8,
            mouse_x: -1,
            mouse_y: -1,
            cursor: None,
            show_grid: true,
            status: String::new(),
            status_t: 0.0,
            status_c: 0xFFFFFFFF,
            pending: Vec::new(),
            was_left: false,
            was_right: false,
            last_paint: None,
        }
    }
}

impl EditorState {
    pub fn open_at(&mut self, zone: u32) {
        self.open = true;
        self.zone = (zone as i32).clamp(0, ZONE_COUNT as i32 - 1) as u32;
        self.status_set("Level editor opened", 0xFF8FD0FF);
    }
    pub fn close(&mut self) {
        self.open = false;
    }
    pub fn status_set(&mut self, s: &str, c: u32) {
        self.status = s.to_string();
        self.status_t = 5.0;
        self.status_c = c;
    }
    pub fn tick(&mut self, dt: f32) {
        if self.status_t > 0.0 {
            self.status_t -= dt;
        }
    }
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
    /// host: take all queued edit actions (forward to sim / wire)
    pub fn drain(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.pending)
    }
    /// host: inform of the GM's current zone (advisory only; edits carry their zone)
    pub fn set_active_zone(&mut self, z: u32) {
        self.active_zone = z;
    }
    pub fn zone_label(&self, z: u32) -> String {
        if z == 0 {
            "Overworld".to_string()
        } else {
            let i = (z - 1) as usize;
            format!("Dungeon {} · Floor {}", i / 4 + 1, i % 4 + 1)
        }
    }

    // ------------------------------------------------------------------ input
    fn screen_to_tile(&self, sx: i32, sy: i32, vw: i32, vh: i32) -> Option<(i32, i32)> {
        let vw2 = vw - EDITOR_TW;
        if sx < 0 || sx >= vw2 {
            return None;
        }
        let mx = vw2 as f32 / 2.0;
        let my = vh as f32 / 2.0;
        let tx = (self.pan_x + (sx as f32 - mx) / self.zoom as f32) as i32;
        let ty = (self.pan_y + (sy as f32 - my) / self.zoom as f32) as i32;
        Some((tx, ty))
    }
    fn tile_in(&self, map: &Map, t: (i32, i32)) -> bool {
        t.0 >= 0 && t.1 >= 0 && t.0 < map.w && t.1 < map.h
    }
    fn pan_by(&mut self, dx: i32, dy: i32) {
        self.pan_x -= dx as f32 / self.zoom as f32;
        self.pan_y -= dy as f32 / self.zoom as f32;
    }

    /// per-frame mouse poll. `map` is the live map of `self.zone` (host-owned).
    pub fn mouse(&mut self, map: &mut Map, sx: i32, sy: i32, left: bool, right: bool) {
        let dx = sx - self.mouse_x;
        let dy = sy - self.mouse_y;
        self.mouse_x = sx;
        self.mouse_y = sy;
        if dx == 0 && dy == 0 && !left && !right {
            return;
        }
        // panning: right button always, left button in Select mode
        if right || (left && self.tool == Tool::Select) {
            self.pan_by(dx, dy);
            self.last_paint = None;
        } else if left && matches!(self.tool, Tool::Paint | Tool::Erase | Tool::SolidOn | Tool::Deco) {
            // drag paint: apply once per tile per stroke
            if let Some(t) = self.cursor {
                if self.tile_in(map, t) {
                    if self.last_paint != Some(t) {
                        self.apply_paint(map, t.0, t.1);
                        self.last_paint = Some(t);
                    }
                } else {
                    self.last_paint = None;
                }
            }
        }
        // click tools: rising left edge
        if left && !self.was_left && matches!(self.tool, Tool::Node | Tool::NodeRemove | Tool::Portal | Tool::Camp) {
            if let Some(t) = self.cursor {
                if self.tile_in(map, t) {
                    self.apply_point(map, t.0, t.1);
                }
            }
        }
        self.was_left = left;
        self.was_right = right;
    }
    /// host: set cursor from screen coords before mouse() (needed for paint target)
    pub fn set_cursor(&mut self, sx: i32, sy: i32, vw: i32, vh: i32) {
        self.cursor = self.screen_to_tile(sx, sy, vw, vh);
    }
    pub fn wheel(&mut self, dy: i32) {
        let mut z = self.zoom - dy;
        if z < 3 { z = 3; }
        if z > 16 { z = 16; }
        if z != self.zoom {
            self.zoom = z;
            self.status_set(&format!("zoom {}", z), 0xFFAAAAAA);
        }
    }
    /// returns true if the key was consumed (host should not route it to the game)
    pub fn key(&mut self, c: char) -> bool {
        if !self.open {
            return false;
        }
        let c = c.to_ascii_lowercase();
        for (i, k) in TOOL_KEYS.iter().enumerate() {
            if c == *k {
                self.tool = TOOLS[i];
                self.status_set(&format!("tool: {}", TOOL_NAMES[i]), 0xFF8FD0FF);
                return true;
            }
        }
        match c {
            'b' => {
                self.brush.biome = (self.brush.biome + 1) % BIOME_NAMES.len() as u8;
                self.status_set(&format!("brush biome: {}", BIOME_NAMES[self.brush.biome as usize]), 0xFF8FD0FF);
                true
            }
            'v' => {
                self.brush.deco = (self.brush.deco + 1) % DECO_NAMES.len() as u8;
                self.status_set(&format!("brush deco: {}", DECO_NAMES[self.brush.deco as usize]), 0xFF8FD0FF);
                true
            }
            'n' => {
                self.brush.node_ty = (self.brush.node_ty + 1) % NODE_NAMES.len() as u8;
                self.status_set(&format!("brush node: {}", NODE_NAMES[self.brush.node_ty as usize]), 0xFF8FD0FF);
                true
            }
            't' => {
                if self.brush.portal_target == u32::MAX {
                    self.brush.portal_target = 0;
                } else {
                    self.brush.portal_target = if self.brush.portal_target + 1 >= ZONE_COUNT {
                        u32::MAX
                    } else {
                        self.brush.portal_target + 1
                    };
                }
                let name = if self.brush.portal_target == u32::MAX {
                    "remove"
                } else {
                    &self.zone_label(self.brush.portal_target)
                };
                self.status_set(&format!("portal target: {}", name), 0xFF8FD0FF);
                true
            }
            '+' | '=' => {
                if self.radius < 3 {
                    self.radius += 1;
                    self.status_set(&format!("brush radius {}", self.radius), 0xFFAAAAAA);
                }
                true
            }
            '-' => {
                if self.radius > 0 {
                    self.radius -= 1;
                    self.status_set(&format!("brush radius {}", self.radius), 0xFFAAAAAA);
                }
                true
            }
            '[' => { self.wheel(1); true }
            ']' => { self.wheel(-1); true }
            'q' => {
                self.zone = if self.zone > 0 { self.zone - 1 } else { ZONE_COUNT - 1 };
                self.center_zone();
                self.status_set(&self.zone_label(self.zone), 0xFFFFD27D);
                true
            }
            'e' => {
                self.zone = (self.zone + 1) % ZONE_COUNT;
                self.center_zone();
                self.status_set(&self.zone_label(self.zone), 0xFFFFD27D);
                true
            }
            '0'..='9' => {
                let z = c as u32 - '0' as u32;
                if z < ZONE_COUNT {
                    self.zone = z;
                    self.center_zone();
                    self.status_set(&self.zone_label(self.zone), 0xFFFFD27D);
                }
                true
            }
            'a'..='g' => {
                let z = 10 + (c as u32 - 'a' as u32);
                if z < ZONE_COUNT {
                    self.zone = z;
                    self.center_zone();
                    self.status_set(&self.zone_label(self.zone), 0xFFFFD27D);
                }
                true
            }
            'g' => {
                self.show_grid = !self.show_grid;
                self.status_set(&format!("grid {}", if self.show_grid { "on" } else { "off" }), 0xFFAAAAAA);
                true
            }
            's' => {
                self.pending.push(Action::SaveLevel(self.zone));
                self.status_set(&format!("saving {} …", self.zone_label(self.zone)), 0xFF7DFF7D);
                true
            }
            'x' => {
                self.pending.push(Action::ResetLevel(self.zone));
                self.status_set(&format!("RESET requested: {}", self.zone_label(self.zone)), 0xFFFF6D6D);
                true
            }
            _ => false,
        }
    }
    fn center_zone(&mut self) {
        // host will recenter when it sees zone changed; default to mid-map
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        self.last_paint = None;
    }

    // ------------------------------------------------------------------ edits
    fn apply_paint(&mut self, map: &mut Map, tx: i32, ty: i32) {
        let r = self.radius as i32;
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy > r * r {
                    continue;
                }
                let x = tx + dx;
                let y = ty + dy;
                if !map.in_bounds(x, y) {
                    continue;
                }
                let i = (y * map.w + x) as usize;
                match self.tool {
                    Tool::Paint => {
                        map.biome[i] = self.brush.biome;
                        map.deco[i] = self.brush.deco;
                        if self.brush.deco != 0 {
                            map.solid[i] = 0;
                        }
                        self.pending.push(Action::EditTile(
                            self.zone, x, y, map.biome[i], map.solid[i], map.deco[i],
                        ));
                    }
                    Tool::Erase => {
                        map.biome[i] = self.brush.biome;
                        map.deco[i] = 0;
                        map.solid[i] = 0;
                        self.pending.push(Action::EditTile(self.zone, x, y, map.biome[i], 0, 0));
                    }
                    Tool::SolidOn => {
                        map.solid[i] = 1;
                        map.deco[i] = 0;
                        self.pending.push(Action::EditTile(self.zone, x, y, map.biome[i], 1, 0));
                    }
                    Tool::Deco => {
                        map.deco[i] = self.brush.deco;
                        if self.brush.deco != 0 {
                            map.solid[i] = 0;
                        }
                        self.pending.push(Action::EditTile(
                            self.zone, x, y, map.biome[i], map.solid[i], map.deco[i],
                        ));
                    }
                    _ => {}
                }
            }
        }
    }
    fn apply_point(&mut self, map: &mut Map, x: i32, y: i32) {
        match self.tool {
            Tool::Node => {
                map.nodes.retain(|n| !(n.x == x && n.y == y));
                let id = 7000 + self.zone * 1000 + (y * 320 + x).max(0) as u32;
                let uses = if self.brush.node_ty == 5 { 3 } else if self.brush.node_ty == 2 { 4 } else { 5 };
                map.nodes.push(lf_world::Node { id, ty: self.brush.node_ty, x, y, uses });
                self.pending.push(Action::EditNode(self.zone, x, y, self.brush.node_ty));
                self.status_set(&format!("node {} @ ({}, {})", NODE_NAMES[self.brush.node_ty as usize], x, y), 0xFF7DFF7D);
            }
            Tool::NodeRemove => {
                let had = map.nodes.iter().any(|n| n.x == x && n.y == y);
                map.nodes.retain(|n| !(n.x == x && n.y == y));
                if had {
                    self.pending.push(Action::EditNode(self.zone, x, y, 255));
                    self.status_set(&format!("node removed @ ({}, {})", x, y), 0xFF7DFF7D);
                }
            }
            Tool::Portal => {
                map.portals.retain(|p| !(p.x == x && p.y == y));
                if self.brush.portal_target != u32::MAX {
                    map.portals.push(lf_world::Portal { x, y, target: self.brush.portal_target });
                    let name = self.zone_label(self.brush.portal_target);
                    self.pending.push(Action::EditPortal(self.zone, x, y, self.brush.portal_target));
                    self.status_set(&format!("portal @ ({}, {}) → {}", x, y, name), 0xFFC99AFF);
                } else {
                    self.pending.push(Action::EditPortal(self.zone, x, y, u32::MAX));
                    self.status_set(&format!("portal removed @ ({}, {})", x, y), 0xFF7DFF7D);
                }
            }
            Tool::Camp => {
                if self.zone != 0 {
                    self.status_set("save camp only exists on the Overworld (zone 0)", 0xFFFF6D6D);
                    return;
                }
                if let Some(t) = map.town.as_mut() {
                    t.save_camp = (x, y);
                    self.pending.push(Action::EditCamp(0, x, y));
                    self.status_set(&format!("save camp → ({}, {})", x, y), 0xFF7DFF7D);
                } else {
                    self.status_set("no town layout in this zone", 0xFFFF6D6D);
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ draw
    pub fn draw(&self, d: &mut DrawList<'_>, map: &Map, font: &Font, vw: i32, vh: i32) {
        if !self.open {
            return;
        }
        let vw2 = vw - EDITOR_TW;
        let mx = vw2 as f32 / 2.0;
        let my = vh as f32 / 2.0;
        let z = self.zoom as f32;

        // dim world behind
        d.rect(0, 0, vw2, vh, rgba(8, 8, 16, 205));

        // visible tile range
        let hw = vw2 as f32 / (2.0 * z);
        let hh = vh as f32 / (2.0 * z);
        let t0x = (self.pan_x - hw) as i32;
        let t1x = (self.pan_x + hw) as i32;
        let t0y = (self.pan_y - hh) as i32;
        let t1y = (self.pan_y + hh) as i32;

        for ty in t0y..=t1y {
            for tx in t0x..=t1x {
                if !map.in_bounds(tx, ty) {
                    continue;
                }
                let i = (ty * map.w + tx) as usize;
                let mut c = biome_color(map.biome[i]);
                let solid = map.solid[i] == 1;
                if solid {
                    c = darken(c, 0.30);
                }
                let sx = (mx + ((tx as f32 + 0.5) - self.pan_x) * z) as i32;
                let sy = (my + ((ty as f32 + 0.5) - self.pan_y) * z) as i32;
                d.rect(sx, sy, self.zoom, self.zoom, c);
                let dc = map.deco[i];
                if dc != 0 && !solid {
                    if self.zoom >= 7 {
                        d.text(sx + 1, sy, DECO_CH[dc.min(24) as usize], 1, deco_color(dc));
                    } else {
                        d.rect(sx + 1, sy + 1, (self.zoom - 2).max(1), (self.zoom - 2).max(1), deco_color(dc));
                    }
                }
            }
        }
        // grid
        if self.show_grid && self.zoom >= 5 {
            for tx in t0x..=t1x {
                let sx = (mx + ((tx as f32 + 0.5) - self.pan_x) * z) as i32;
                d.line(sx, 0, sx, vh, 1, rgba(255, 255, 255, 10));
            }
            for ty in t0y..=t1y {
                let sy = (my + ((ty as f32 + 0.5) - self.pan_y) * z) as i32;
                d.line(0, sy, vw2, sy, 1, rgba(255, 255, 255, 10));
            }
        }
        // nodes
        for n in &map.nodes {
            let sx = (mx + ((n.x as f32 + 0.5) - self.pan_x) * z) as i32;
            let sy = (my + ((n.y as f32 + 0.5) - self.pan_y) * z) as i32;
            if sx < 0 || sy < 0 || sx >= vw2 || sy >= vh {
                continue;
            }
            d.circle(sx, sy, z * 0.38, node_color(n.ty));
            if self.zoom >= 7 {
                d.text(sx + 1, sy, &node_ch(n.ty), 1, 0xFFFFFFFF);
            }
        }
        // portals
        for p in &map.portals {
            let sx = (mx + ((p.x as f32 + 0.5) - self.pan_x) * z) as i32;
            let sy = (my + ((p.y as f32 + 0.5) - self.pan_y) * z) as i32;
            if sx < 0 || sy < 0 || sx >= vw2 || sy >= vh {
                continue;
            }
            d.ring(sx, sy, z * 0.5, 2, 0xFFB060FF);
            if self.zoom >= 7 {
                d.text(sx + 1, sy, "P", 1, 0xFFD0A0FF);
            }
        }
        // town landmarks (overworld)
        if self.zone == 0 {
            if let Some(t) = map.town.as_ref() {
                let t2 = *t;
                let mut m2 = |sx_base: i32, sy_base: i32, s: &str, c: u32, tx: i32, ty: i32| {
                    let sx = (mx + ((tx as f32 + 0.5) - self.pan_x) * z) as i32 + sx_base;
                    let sy = (my + ((ty as f32 + 0.5) - self.pan_y) * z) as i32 + sy_base;
                    if sx >= 0 && sy >= 0 && sx < vw2 && sy < vh {
                        d.circle(sx, sy, z * 0.45, c);
                        d.text(sx + 1, sy, s, 1, 0xFFFFFFFF);
                    }
                };
                m2(0, 0, "C", 0xFFFF9040, t2.save_camp.0, t2.save_camp.1);
                m2(0, 0, "F", 0xFF60C0E0, t2.fountain.0, t2.fountain.1);
                m2(0, 0, "G", 0xFFC0C0D0, t2.castle_gate.0, t2.castle_gate.1);
                m2(0, 0, "T", 0xFFFFD070, t2.throne.0, t2.throne.1);
                let ax = (mx + ((t2.arena_center.0 as f32 + 0.5) - self.pan_x) * z) as i32;
                let ay = (my + ((t2.arena_center.1 as f32 + 0.5) - self.pan_y) * z) as i32;
                d.ring(ax, ay, t2.arena_r as f32 * z, 2, rgba(255, 90, 90, 160));
            }
        }
        // cursor
        if let Some((cx, cy)) = self.cursor {
            if cx >= 0 && cy >= 0 && cx < map.w && cy < map.h {
                let sx = (mx + ((cx as f32 + 0.5) - self.pan_x) * z) as i32;
                let sy = (my + ((cy as f32 + 0.5) - self.pan_y) * z) as i32;
                if self.radius > 0 {
                    let rr = (self.radius as f32 + 0.5) * z;
                    d.ring(sx, sy, rr, 2, rgba(255, 200, 60, 140));
                }
                d.recto(sx, sy, self.zoom, self.zoom, 2, rgba(255, 255, 255, 235));
            }
        }
        self.draw_toolbar(d, font, vh);
    }

    fn draw_toolbar(&self, d: &mut DrawList<'_>, font: &Font, vh: i32) {
        let w = EDITOR_TW;
        d.rect(0, 0, w, vh, rgba(14, 14, 22, 245));
        d.line(w - 1, 0, w - 1, vh, 1, rgba(90, 90, 130, 255));
        d.text(8, 8, "LEVEL EDITOR", 2, 0xFFFFD27D);
        d.text(8, 24, "GM tool — edits persist to SQLite", 1, 0xFF9090A8);
        let _ = font;

        // zone
        let zl = self.zone_label(self.zone);
        d.text(8, 48, "Zone", 1, 0xFF9090A8);
        d.text(8, 62, &format!("{} / {}", self.zone, zl), 1, 0xFFE8E8F0);
        d.text(8, 76, "q/e cycle · 0-9 · a-g", 1, 0xFF707088);
        if self.zone != self.active_zone {
            d.text(8, 90, &format!("you are in zone {} (edits still apply)", self.active_zone), 1, 0xFFFFB060);
        }

        // tools
        d.text(8, 112, "Tools", 1, 0xFF9090A8);
        for (i, t) in TOOLS.iter().enumerate() {
            let y = 126 + i as i32 * 15;
            let cur = t == &self.tool;
            if cur {
                d.rect(6, y - 2, w - 12, 13, rgba(255, 200, 60, 46));
            }
            d.text(10, y, &TOOL_KEYS[i].to_string(), 1, if cur { 0xFFFFD27D } else { 0xFF808098 });
            d.text(24, y, TOOL_NAMES[i], 1, if cur { 0xFFFFFFFF } else { 0xFFB0B0C8 });
        }
        let ty = 126 + 9 * 15 + 4;

        // brush
        d.text(8, ty, "Brush", 1, 0xFF9090A8);
        let mut y = ty + 14;
        d.rect(10, y + 1, 8, 8, biome_color(self.brush.biome));
        d.text(24, y, &format!("biome: {} (b)", BIOME_NAMES[self.brush.biome.min(11) as usize]), 1, 0xFFD0D0E0);
        y += 14;
        d.text(24, y, &format!("deco: {} (v)", DECO_NAMES[self.brush.deco.min(24) as usize]), 1, 0xFFD0D0E0);
        y += 14;
        d.rect(10, y + 1, 8, 8, node_color(self.brush.node_ty));
        d.text(24, y, &format!("node: {} (n)", NODE_NAMES[self.brush.node_ty.min(5) as usize]), 1, 0xFFD0D0E0);
        y += 14;
        let pt = if self.brush.portal_target == u32::MAX {
            "remove (t)".to_string()
        } else {
            format!("→ {} (t)", self.zone_label(self.brush.portal_target))
        };
        d.text(24, y, &pt, 1, 0xFFD0D0E0);
        y += 14;
        d.text(24, y, &format!("radius: {} (+/-)", self.radius), 1, 0xFFD0D0E0);
        y += 16;

        // actions
        d.rect(6, y, w - 12, 34, rgba(40, 90, 40, 90));
        d.text(10, y + 3, "s  SAVE level", 1, 0xFF7DFF7D);
        d.text(10, y + 17, "x  RESET to procedural", 1, 0xFFFF6D6D);
        y += 38;
        d.text(8, y, "g grid · [ ] zoom", 1, 0xFF707088);
        d.text(8, y + 13, "RMB pan · ESC close", 1, 0xFF707088);

        // pending + status
        if !self.pending.is_empty() {
            d.text(8, vh - 40, &format!("{} edit(s) queued → press S", self.pending.len()), 1, 0xFFFFB060);
        }
        if self.status_t > 0.0 && !self.status.is_empty() {
            d.text(8, vh - 24, &self.status, 1, self.status_c);
        }
        d.text(8, vh - 11, &format!("zoom {} @ ({:.0},{:.0})", self.zoom, self.pan_x, self.pan_y), 1, 0xFF55556A);
    }
}

// ------------------------------------------------------------------ palette
pub fn biome_color(b: u8) -> u32 {
    match b {
        0 => 0xFF3F7D3C, 1 => 0xFF2E5A28, 2 => 0xFFC8A45E, 3 => 0xFFD8E4EC, 4 => 0xFF4E5F3A,
        5 => 0xFF2F5F8F, 6 => 0xFF8F7F5F, 7 => 0xFF9C9C9C, 8 => 0xFFA89C8C, 9 => 0xFF66666E,
        10 => 0xFF7C4A4A, _ => 0xFF8C7C6A,
    }
}
fn darken(c: u32, f: f32) -> u32 {
    let r = (((c >> 16) & 0xff) as f32 * f) as u8;
    let g = (((c >> 8) & 0xff) as f32 * f) as u8;
    let b = ((c & 0xff) as f32 * f) as u8;
    rgba(r, g, b, 255)
}
fn deco_color(dc: u8) -> u32 {
    match dc {
        1 | 2 | 8 => 0xFF2F9C3F,
        3 => 0xFF9A9A9A,
        4 => 0xFF6F9C4A,
        5 => 0xFFCFE8F0,
        6 => 0xFF5FAE6F,
        7 => 0xFFD070C0,
        9 => 0xFFA08050,
        10 => 0xFFC05050,
        11 => 0xFF5070C0,
        12 => 0xFF8A6A40,
        13 => 0xFFB09878,
        14 => 0xFF7A5A30,
        15 | 16 => 0xFFB8B8C8,
        17 => 0xFF7088A0,
        18 => 0xFFC0A050,
        19 => 0xFFFF8030,
        20 => 0xFF60E8E0,
        21 => 0xFF9A8A70,
        22 => 0xFFB07850,
        23 => 0xFFA080C0,
        24 => 0xFFC03030,
        _ => 0xFFFFFFFF,
    }
}
pub fn node_color(ty: u8) -> u32 {
    match ty {
        0 => 0xFF8A5A2A,
        1 => 0xFF9A9A9A,
        2 => 0xFF7A8A9A,
        3 => 0xFF4AC74A,
        4 => 0xFFA0E040,
        _ => 0xFFC050E0,
    }
}
fn node_ch(ty: u8) -> String {
    match ty {
        0 => "W".to_string(),
        1 => "S".to_string(),
        2 => "I".to_string(),
        3 => "H".to_string(),
        4 => "L".to_string(),
        _ => "G".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// every palette color the editor draws must carry an opaque alpha byte —
    /// a 24-bit literal (alpha 0x00) blends to nothing in put() and never
    /// draws
    #[test]
    fn palette_colors_are_opaque() {
        for b in 0..12u8 {
            assert_eq!(biome_color(b) >> 24, 0xFF, "biome {b}");
        }
        for dc in 0..25u8 {
            assert_eq!(deco_color(dc) >> 24, 0xFF, "deco {dc}");
        }
        for nt in 0..6u8 {
            assert_eq!(node_color(nt) >> 24, 0xFF, "node {nt}");
        }
    }
}
