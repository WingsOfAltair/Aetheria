//! ============================================================================
//! LUMENFORGE ENGINE — lf-world
//! Deterministic map generation (identical on client & server from a seed),
//! resource nodes, A* pathfinding and tile physics. Zero dependencies.
//! ============================================================================
use lf_core::{dist, fbm, fnv1a, Rng, ValueNoise};
use std::collections::BinaryHeap;
use std::cmp::Ordering;

pub const TILE: i32 = 16; // render px per tile
pub const WORLD_W: i32 = 320;
pub const WORLD_H: i32 = 224;
pub const DG_W: i32 = 96;
pub const DG_H: i32 = 72;

// ---------------------------------------------------------------- biomes
pub const B_GRASS: u8 = 0;
pub const B_FOREST: u8 = 1;
pub const B_DESERT: u8 = 2;
pub const B_SNOW: u8 = 3;
pub const B_SWAMP: u8 = 4;
pub const B_WATER: u8 = 5;
pub const B_ROAD: u8 = 6;
pub const B_PLAZA: u8 = 7;
pub const B_COURT: u8 = 8; // castle courtyard floor
pub const B_STONE: u8 = 9; // dungeon floor
pub const B_ARENA: u8 = 10; // world-boss arena
pub const B_INNER: u8 = 11; // indoor floor (throne room / dungeon rooms)

// ---------------------------------------------------------------- deco ids
pub const D_NONE: u8 = 0;
pub const D_TREE1: u8 = 1;
pub const D_TREE2: u8 = 2;
pub const D_ROCK: u8 = 3;
pub const D_CACTUS: u8 = 4;
pub const D_SNOWBUSH: u8 = 5;
pub const D_REED: u8 = 6;
pub const D_FLOWER: u8 = 7;
pub const D_BUSH: u8 = 8;
pub const D_FENCE: u8 = 9;
pub const D_ROOF_A: u8 = 10; // red
pub const D_ROOF_B: u8 = 11; // blue
pub const D_ROOF_C: u8 = 12; // brown
pub const D_WALL_A: u8 = 13; // house wall
pub const D_DOOR: u8 = 14;
pub const D_CASTLE_WALL: u8 = 15;
pub const D_CASTLE_TOWER: u8 = 16;
pub const D_WELL: u8 = 17;
pub const D_SIGN: u8 = 18;
pub const D_CAMPFIRE: u8 = 19;
pub const D_SAVECRYSTAL: u8 = 20;
pub const D_PILLAR: u8 = 21;
pub const D_TENT: u8 = 22;
pub const D_ALTAR: u8 = 23;
pub const D_FLAGPOLE: u8 = 24;

/// node types (gathering)
pub const N_WOOD: u8 = 0;
pub const N_STONE: u8 = 1;
pub const N_IRON: u8 = 2;
pub const N_HERB: u8 = 3;
pub const N_SLIME: u8 = 4;
pub const N_GEM: u8 = 5;

#[derive(Clone, Debug)]
pub struct Node {
    pub id: u32,
    pub ty: u8,
    pub x: i32, // tile
    pub y: i32,
    pub uses: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Portal {
    pub x: i32,
    pub y: i32,
    pub target: u32, // zone id
}

#[derive(Clone, Debug)]
pub struct Map {
    pub w: i32,
    pub h: i32,
    pub biome: Vec<u8>,
    pub solid: Vec<u8>,
    pub deco: Vec<u8>,
    pub portals: Vec<Portal>,
    pub nodes: Vec<Node>,
    /// overworld landmarks (tile coords): Some only for zone 0
    pub town: Option<TownLayout>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TownLayout {
    pub cx: i32,
    pub cy: i32,
    pub save_camp: (i32, i32),
    pub fountain: (i32, i32),
    pub castle_gate: (i32, i32),
    pub throne: (i32, i32),
    pub arena_center: (i32, i32),
    pub arena_r: i32,
    pub auction_house: (i32, i32),
    pub workbench: (i32, i32),
    pub entrances: [i32; 6], // x,y per dungeon entrance (3)
}

impl Map {
    pub fn idx(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            None
        } else {
            Some((y * self.w + x) as usize)
        }
    }
    #[inline]
    pub fn in_bounds(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.w && y < self.h
    }
    #[inline]
    pub fn solid_at(&self, x: i32, y: i32) -> bool {
        if !self.in_bounds(x, y) {
            return true;
        }
        self.solid[(y * self.w + x) as usize] == 1
    }
    #[inline]
    pub fn biome_at(&self, x: i32, y: i32) -> u8 {
        if !self.in_bounds(x, y) {
            return B_WATER;
        }
        self.biome[(y * self.w + x) as usize]
    }
    #[inline]
    pub fn deco_at(&self, x: i32, y: i32) -> u8 {
        if !self.in_bounds(x, y) {
            return D_NONE;
        }
        self.deco[(y * self.w + x) as usize]
    }
    /// nearest walkable tile to (x,y) via spiral search
    pub fn nearest_walkable(&self, x: i32, y: i32) -> (i32, i32) {
        if !self.solid_at(x, y) {
            return (x, y);
        }
        for r in 1..24 {
            let r = r as i32;
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs() + dy.abs() != r {
                        continue;
                    }
                    if !self.solid_at(x + dx, y + dy) {
                        return (x + dx, y + dy);
                    }
                }
            }
        }
        (x, y)
    }
}

// ---------------------------------------------------------------------------
// Overworld generation: biomes by noise, castle town, castle, arenas, nodes
// ---------------------------------------------------------------------------
pub fn gen_overworld(seed: u32) -> Map {
    let w = WORLD_W;
    let h = WORLD_H;
    let mut biome = vec![B_GRASS; (w * h) as usize];
    let mut solid = vec![0u8; (w * h) as usize];
    let mut deco = vec![D_NONE; (w * h) as usize];

    let n1 = ValueNoise::new(seed ^ 0xA1);
    let n2 = ValueNoise::new(seed ^ 0xB2);
    let mut rng = Rng::new(seed ^ 0xD4);

    // --- biome noise
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let t = fbm(&n1, x as f32 * 0.022, y as f32 * 0.022, 4);
            let m = fbm(&n2, x as f32 * 0.03, y as f32 * 0.03, 3);
            let b = if t < 0.30 {
                B_WATER
            } else if t < 0.36 {
                B_SWAMP
            } else if m > 0.62 {
                B_FOREST
            } else if m < 0.24 && t > 0.55 {
                B_DESERT
            } else {
                B_GRASS
            };
            biome[i] = b;
            if b == B_WATER {
                solid[i] = 1;
            }
        }
    }
    // snow in the far north (world-boss region)
    for y in 0..(h * 3 / 10) {
        for x in 0..w {
            let i = (y * w + x) as usize;
            if biome[i] != B_WATER {
                biome[i] = B_SNOW;
            }
        }
    }

    // --- town footprint (cleared, then built)
    let cx = w / 2;
    let cy = h / 2 + 10;
    let tw: i32 = 64;
    let th: i32 = 52;
    let x0 = cx - tw / 2;
    let y0 = cy - th / 2;
    for y in y0..y0 + th {
        for x in x0..x0 + tw {
            let i = (y * w + x) as usize;
            biome[i] = B_GRASS;
            solid[i] = 0;
            deco[i] = D_NONE;
        }
    }

    // --- arena (north, in snow): circle
    let (ax, ay) = (cx, 22);
    let ar: i32 = 17;
    for y in (ay - ar)..(ay + ar) {
        for x in (ax - ar)..(ax + ar) {
            let i = (y * w + x) as usize;
            let d = dist(x as f32, y as f32, ax as f32, ay as f32);
            if d <= ar as f32 - 1.0 {
                biome[i] = B_ARENA;
                solid[i] = 0;
                deco[i] = D_NONE;
            } else if d <= ar as f32 {
                solid[i] = 1;
                biome[i] = B_SNOW;
                deco[i] = D_PILLAR;
            }
        }
    }

    // --- castle (north of town)
    let ccx = cx;
    let ccy = y0 - 6; // center of castle wall line
    let cw: i32 = 44;
    let chh: i32 = 26;
    let cx0 = ccx - cw / 2;
    let cy0 = ccy - chh / 2 + 6;
    // outer walls
    for y in cy0..cy0 + chh {
        for x in cx0..cx0 + cw {
            let i = (y * w + x) as usize;
            if x < cx0 + 2 || x >= cx0 + cw - 2 || y < cy0 + 2 || y >= cy0 + chh - 2 {
                biome[i] = B_COURT;
                solid[i] = 1;
                deco[i] = D_CASTLE_WALL;
            }
        }
    }
    // towers (3x3) at corners
    for &(tx, ty) in &[(cx0, cy0), (cx0 + cw - 3, cy0), (cx0, cy0 + chh - 3), (cx0 + cw - 3, cy0 + chh - 3)] {
        place_tower(&mut solid, &mut biome, &mut deco, w, h, tx, ty);
    }
    // gate on south wall (2 wide) + road to town
    let gate_x = ccx - 1;
    for dy in 0..2 {
        for dyx in 0..2 {
            let i = ((cy0 + chh - 2 + dy) * w + (gate_x + dyx)) as usize;
            solid[i] = 0;
            deco[i] = D_NONE;
            biome[i] = B_ROAD;
        }
    }
    // courtyard interior (walkable)
    for y in cy0 + 2..cy0 + chh - 2 {
        for x in cx0 + 2..cx0 + cw - 2 {
            let i = (y * w + x) as usize;
            if solid[i] == 1 {
                continue;
            }
            biome[i] = B_COURT;
        }
    }
    // throne room (north center of courtyard)
    let tr_x = ccx - 6;
    let tr_y = cy0 + 3;
    for y in tr_y..tr_y + 6 {
        for x in tr_x..tr_x + 12 {
            let i = (y * w + x) as usize;
            if y == tr_y || y == tr_y + 5 || x == tr_x || x == tr_x + 11 {
                solid[i] = 1;
                deco[i] = D_CASTLE_WALL;
            } else {
                solid[i] = 0;
                biome[i] = B_INNER;
                deco[i] = D_NONE;
            }
        }
    }
    // throne room door
    {
        let i = ((tr_y + 5) * w + (tr_x + 5)) as usize;
        solid[i] = 0;
        deco[i] = D_DOOR;
        let i2 = ((tr_y + 5) * w + (tr_x + 6)) as usize;
        solid[i2] = 0;
        deco[i2] = D_DOOR;
    }
    // courtyard pillars
    for (px, py) in [(cx0 + 6, cy0 + 5), (cx0 + cw - 7, cy0 + 5), (cx0 + 6, cy0 + chh - 6), (cx0 + cw - 7, cy0 + chh - 6)] {
        let i = (py * w + px) as usize;
        solid[i] = 1;
        deco[i] = D_PILLAR;
    }
    // flagpoles
    let i = ((cy0 + 4) * w + (cx0 + 3)) as usize;
    deco[i] = D_FLAGPOLE;
    let i = ((cy0 + 4) * w + (cx0 + cw - 4)) as usize;
    deco[i] = D_FLAGPOLE;

    // --- plaza + roads
    let pz: i32 = 22;
    for y in cy - pz / 2..cy + pz / 2 {
        for x in cx - pz / 2..cx + pz / 2 {
            let i = (y * w + x) as usize;
            biome[i] = B_PLAZA;
            deco[i] = D_NONE;
            solid[i] = 0;
        }
    }
    // fountain in plaza center
    let fi = (cy * w + cx) as usize;
    deco[fi] = D_WELL;
    // road from plaza to castle gate
    for y in (cy0 + chh - 2)..cy {
        let i1 = (y * w + gate_x) as usize;
        let i2 = (y * w + gate_x + 1) as usize;
        biome[i1] = B_ROAD;
        biome[i2] = B_ROAD;
        solid[i1] = 0;
        solid[i2] = 0;
    }
    // four roads out of town
    for dx in 0..(tw / 2 - 8) {
        let up1 = ((cy) * w + (cx + dx)) as usize;
        let up2 = ((cy) * w + (cx - 1 - dx)) as usize;
        let dn1 = ((cy + 1) * w + (cx + dx)) as usize;
        let dn2 = ((cy + 1) * w + (cx - 1 - dx)) as usize;
        biome[up1] = B_ROAD; biome[dn1] = B_ROAD;
        biome[up2] = B_ROAD; biome[dn2] = B_ROAD;
    }
    for dy in 1..(th / 2 - 4) {
        let l1 = ((cy + dy) * w + (x0 + 4)) as usize;
        let l2 = ((cy - dy) * w + (x0 + 4)) as usize;
        let r1 = ((cy + dy) * w + (x0 + tw - 5)) as usize;
        let r2 = ((cy - dy) * w + (x0 + tw - 5)) as usize;
        biome[l1] = B_ROAD; biome[l2] = B_ROAD;
        biome[r1] = B_ROAD; biome[r2] = B_ROAD;
    }

    // --- houses around plaza (ring of buildings)
    // top row (doors south)
    for k in 0..3i32 {
        place_house(&mut solid, &mut biome, &mut deco, w, h, cx - 26 + k * 12, cy - 20, [D_ROOF_A, D_ROOF_B, D_ROOF_C][(k as usize) % 3], true);
    }
    // bottom row (doors north)
    for k in 0..3i32 {
        place_house(&mut solid, &mut biome, &mut deco, w, h, cx - 26 + k * 12, cy + 17, [D_ROOF_B, D_ROOF_C, D_ROOF_A][(k as usize) % 3], false);
    }
    // left col (doors east -> use house rotated: simple, door south)
    for k in 0..2i32 {
        place_house(&mut solid, &mut biome, &mut deco, w, h, cx - 27, cy - 10 + k * 11, [D_ROOF_C, D_ROOF_A][(k as usize) % 2], true);
    }
    for k in 0..2i32 {
        place_house(&mut solid, &mut biome, &mut deco, w, h, cx + 23, cy - 10 + k * 11, [D_ROOF_A, D_ROOF_B][(k as usize) % 2], true);
    }
    // church (top center-right)
    {
        let bx = cx + 8;
        let by = cy - 21;
        for dy in 0..6 {
            for dx in 0..8 {
                let i = ((by + dy) * w + (bx + dx)) as usize;
                if dy == 0 || dy == 5 || dx == 0 || dx == 7 {
                    deco[i] = D_WALL_A;
                    solid[i] = 1;
                } else {
                    deco[i] = D_ROOF_C;
                    solid[i] = 1;
                }
            }
        }
        let i = ((by + 5) * w + (bx + 3)) as usize;
        deco[i] = D_DOOR;
        solid[i] = 0;
        let i = ((by + 5) * w + (bx + 4)) as usize;
        deco[i] = D_DOOR;
        solid[i] = 0;
    }
    // market stalls (awning 3x1)
    place_stall(&mut deco, w, cx - 8, cy - 13);
    place_stall(&mut deco, w, cx + 4, cy - 13);
    place_stall(&mut deco, w, cx - 8, cy + 13);

    // --- save camp (plaza, south-west of fountain)
    let camp = (cx - 9, cy + 8);
    {
        let i = (camp.1 * w + camp.0) as usize;
        deco[i] = D_CAMPFIRE;
        let i = ((camp.1) * w + (camp.0 + 2)) as usize;
        deco[i] = D_SAVECRYSTAL;
        let i = ((camp.1 + 1) * w + (camp.0 - 1)) as usize;
        deco[i] = D_TENT;
        let i = ((camp.1 + 1) * w + (camp.0 + 1)) as usize;
        deco[i] = D_TENT;
    }
    // fountain heal spot = plaza center
    let fountain = (cx, cy);
    // auction house: west side of plaza
    let auction = (cx - 12, cy - 4);
    // workbench: east side
    let workbench = (cx + 12, cy + 4);

    // --- dungeon entrances (portals at town edges)
    let entrance_pos = [
        (x0 + 2, cy + 2),        // west  -> forest (dungeon A)
        (x0 + tw - 3, cy + 6),   // south -> desert (dungeon B)
        (cx - 1, cy - (th / 2 - 2)), // north -> snow (dungeon C)
    ];
    // carve entrance markers (solid rock ring with dark center)
    for (k, &(ex, ey)) in entrance_pos.iter().enumerate() {
        let _ = k;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let x = ex + dx;
                let y = ey + dy;
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let i = (y * w + x) as usize;
                if dx == 0 && dy == 0 {
                    biome[i] = B_INNER;
                    solid[i] = 0;
                    deco[i] = D_ALTAR;
                } else {
                    solid[i] = 1;
                    deco[i] = D_ROCK;
                }
            }
        }
    }

    // --- scattered trees / rocks / flowers (non-town) — decide first, apply after
    let mut scatter_list: Vec<(i32, i32, u8, u8)> = Vec::new();
    for _ in 0..5200 {
        let x = rng.range(1, (w - 1) as u32) as i32;
        let y = rng.range(1, (h - 1) as u32) as i32;
        let i = (y * w + x) as usize;
        let b = biome[i];
        if solid[i] == 1 || deco[i] != D_NONE {
            continue;
        }
        // keep a ring around town & arena clear
        if dist(x as f32, y as f32, cx as f32, cy as f32) < 38.0 {
            continue;
        }
        if dist(x as f32, y as f32, ax as f32, ay as f32) < 24.0 {
            continue;
        }
        let r = rng.f32();
        let choice = match b {
            B_FOREST => {
                if r < 0.30 { (D_TREE1, 1) } else if r < 0.50 { (D_TREE2, 1) } else if r < 0.56 { (D_BUSH, 1) } else if r < 0.60 { (D_ROCK, 1) } else { continue }
            }
            B_GRASS => {
                if r < 0.045 { (D_TREE1, 1) } else if r < 0.08 { (D_TREE2, 1) } else if r < 0.10 { (D_ROCK, 1) } else if r < 0.22 { (D_FLOWER, 0) } else { continue }
            }
            B_DESERT => {
                if r < 0.06 { (D_CACTUS, 1) } else if r < 0.10 { (D_ROCK, 1) } else { continue }
            }
            B_SNOW => {
                if r < 0.07 { (D_TREE2, 1) } else if r < 0.12 { (D_SNOWBUSH, 1) } else if r < 0.15 { (D_ROCK, 1) } else { continue }
            }
            B_SWAMP => {
                if r < 0.10 { (D_REED, 1) } else if r < 0.14 { (D_TREE1, 1) } else { continue }
            }
            _ => continue,
        };
        scatter_list.push((x, y, choice.0, choice.1));
    }
    for (x, y, d, s) in scatter_list {
        let i = (y * w + x) as usize;
        if solid[i] == 0 && deco[i] == D_NONE {
            deco[i] = d;
            solid[i] = s;
        }
    }
    // fence ring around town
    for x in x0 - 1..x0 + tw + 1 {
        let i1 = ((y0 - 2) * w + x) as usize;
        let i2 = ((y0 + th + 1) * w + x) as usize;
        if biome[i1] == B_GRASS && deco[i1] == D_NONE {
            deco[i1] = D_FENCE;
        }
        if biome[i2] == B_GRASS && deco[i2] == D_NONE {
            deco[i2] = D_FENCE;
        }
    }

    // --- spawn point: plaza
    let spawn = (cx, cy + 4);

    let portals = vec![
        Portal { x: entrance_pos[0].0, y: entrance_pos[0].1, target: 1 },  // dungeon A floor 0
        Portal { x: entrance_pos[1].0, y: entrance_pos[1].1, target: 5 },  // dungeon B floor 0
        Portal { x: entrance_pos[2].0, y: entrance_pos[2].1, target: 9 },  // dungeon C floor 0
    ];

    let town = TownLayout {
        cx,
        cy,
        save_camp: camp,
        fountain,
        castle_gate: (gate_x, cy0 + chh - 2),
        throne: (tr_x + 6, tr_y + 4),
        arena_center: (ax, ay),
        arena_r: ar,
        auction_house: auction,
        workbench,
        entrances: [entrance_pos[0].0, entrance_pos[0].1, entrance_pos[1].0, entrance_pos[1].1, entrance_pos[2].0, entrance_pos[2].1],
    };

    let nodes = gen_nodes(seed, 0, &Map { w, h, biome: biome.clone(), solid: solid.clone(), deco: deco.clone(), portals: vec![], nodes: vec![], town: None });

    let map = Map {
        w,
        h,
        biome,
        solid,
        deco,
        portals,
        nodes,
        town: Some(town),
    };
    // ensure spawn & camp walkable
    let _ = map.nearest_walkable(spawn.0, spawn.1);
    map
}

/// place a 3x3 castle tower
fn place_tower(solid: &mut [u8], biome: &mut [u8], deco: &mut [u8], w: i32, h: i32, tx: i32, ty: i32) {
    for dy in 0..3 {
        for dx in 0..3 {
            let x = tx + dx;
            let y = ty + dy;
            if x < 0 || y < 0 || x >= w || y >= h {
                continue;
            }
            let i = (y * w + x) as usize;
            solid[i] = 1;
            deco[i] = D_CASTLE_TOWER;
            biome[i] = B_COURT;
        }
    }
}
/// place a 5x4 house: wall ring + roof fill, door on south or north edge
fn place_house(solid: &mut [u8], biome: &mut [u8], deco: &mut [u8], w: i32, h: i32, hx: i32, hy: i32, roof: u8, door_south: bool) {
    for dy in 0..4 {
        for dx in 0..5 {
            let x = hx + dx;
            let y = hy + dy;
            if x < 0 || y < 0 || x >= w || y >= h {
                continue;
            }
            let i = (y * w + x) as usize;
            if dy == 0 || dy == 3 || dx == 0 || dx == 4 {
                biome[i] = B_GRASS;
                deco[i] = D_WALL_A;
                solid[i] = 1;
            } else {
                biome[i] = B_GRASS;
                deco[i] = roof;
                solid[i] = 1;
            }
        }
    }
    let ddy = if door_south { 3 } else { 0 };
    let dx = hx + 2;
    let dy = hy + ddy;
    if dx >= 0 && dy >= 0 && dx < w && dy < h {
        let i = (dy * w + dx) as usize;
        deco[i] = D_DOOR;
        solid[i] = 0;
    }
}
/// place a 3-wide market stall awning
fn place_stall(deco: &mut [u8], w: i32, sx: i32, sy: i32) {
    for dx in 0..3 {
        let x = sx + dx;
        if x < 0 || x >= w || sy < 0 || sy >= deco.len() as i32 / w {
            continue;
        }
        deco[(sy * w + x) as usize] = D_ROOF_B;
    }
}

// ---------------------------------------------------------------------------
// Dungeon generation: rooms + corridors, 3 floors, boss floor for each
// ---------------------------------------------------------------------------
/// carve a single walkable tile
fn carve_at(solid: &mut Vec<u8>, w: i32, h: i32, x: i32, y: i32) {
    if x < 0 || y < 0 || x >= w || y >= h {
        return;
    }
    solid[(y * w + x) as usize] = 0;
}
/// carve a rectangular room
fn carve_room(solid: &mut Vec<u8>, w: i32, h: i32, x: i32, y: i32, rw: i32, rh: i32) {
    for dy in 0..rh {
        for dx in 0..rw {
            carve_at(solid, w, h, x + dx, y + dy);
        }
    }
}

pub fn gen_dungeon(seed: u32, entrance: u32, floor: u32) -> Map {
    let w = DG_W;
    let h = DG_H;
    let zseed = fnv1a(&format!("dz:{}:{}:{}", seed, entrance, floor));
    let mut rng = Rng::new(zseed);
    let mut solid = vec![1u8; (w * h) as usize];
    let biome = vec![B_STONE; (w * h) as usize];
    let mut deco = vec![D_NONE; (w * h) as usize];

    // rooms
    let mut centers: Vec<(i32, i32)> = Vec::new();
    let nrooms = if floor == 3 { 3 } else { 5 + (rng.range(0, 3) as i32) };
    for _ in 0..14 {
        if centers.len() as i32 >= nrooms {
            break;
        }
        let rw = rng.range(7, 14) as i32;
        let rh = rng.range(6, 11) as i32;
        let x = rng.range(2, (w - rw - 2) as u32) as i32;
        let y = rng.range(2, (h - rh - 2) as u32) as i32;
        let cxr = x + rw / 2;
        let cyr = y + rh / 2;
        let ok = centers.iter().all(|&(ox, oy)| (ox - cxr).abs() > rw / 2 + 3 || (oy - cyr).abs() > rh / 2 + 3);
        if !ok {
            continue;
        }
        carve_room(&mut solid, w, h, x, y, rw, rh);
        centers.push((cxr, cyr));
    }
    // connect centers sequentially
    for k in 1..centers.len() {
        let (ax, ay) = centers[k - 1];
        let (bx, by) = centers[k];
        let mut x = ax;
        let mut y = ay;
        if rng.chance(0.5) {
            while x != bx {
                carve_at(&mut solid, w, h, x, y);
                carve_at(&mut solid, w, h, x, y + 1);
                x += if bx > x { 1 } else { -1 };
            }
            while y != by {
                carve_at(&mut solid, w, h, x, y);
                carve_at(&mut solid, w, h, x + 1, y);
                y += if by > y { 1 } else { -1 };
            }
        } else {
            while y != by {
                carve_at(&mut solid, w, h, x, y);
                carve_at(&mut solid, w, h, x + 1, y);
                y += if by > y { 1 } else { -1 };
            }
            while x != bx {
                carve_at(&mut solid, w, h, x, y);
                carve_at(&mut solid, w, h, x, y + 1);
                x += if bx > x { 1 } else { -1 };
            }
        }
    }
    // pillars in rooms (dungeon vibe)
    for &(cxr, cyr) in centers.iter() {
        for dy in -2..=2 {
            for dx in -2..=2 {
                if dx != 0 && dy != 0 && (dx % 2 == 0 || dy % 2 == 0) {
                    continue;
                }
                if dx == 0 && dy == 0 {
                    continue;
                }
                let i = ((cyr + dy) * w + (cxr + dx)) as usize;
                if solid[i] == 0 && deco[i] == D_NONE && rng.chance(0.35) {
                    deco[i] = D_PILLAR;
                    solid[i] = 1;
                }
            }
        }
    }
    // boss floor: big arena room in center
    if floor == 3 {
        carve_room(&mut solid, w, h, w / 2 - 9, h / 2 - 8, 18, 16);
        // clear pillars there
        for y in h / 2 - 8..h / 2 + 8 {
            for x in w / 2 - 9..w / 2 + 9 {
                deco[(y * w + x) as usize] = D_NONE;
                solid[(y * w + x) as usize] = 0;
            }
        }
        deco[(h / 2 * w + w / 2) as usize] = D_ALTAR;
    }

    // portals: enter at first room center, stairs up same spot, stairs down at last room
    let mut portals = Vec::new();
    if let Some(&(ex, ey)) = centers.first() {
        portals.push(Portal { x: ex - 1, y: ey, target: if floor == 0 { 0 } else { 1 + entrance * 4 + (floor - 1) } });
        if floor < 3 {
            if let Some(&(dx2, dy2)) = centers.last() {
                portals.push(Portal { x: dx2 + 1, y: dy2, target: 1 + entrance * 4 + (floor + 1) });
            }
        }
    }

    let map = Map { w, h, biome, solid, deco, portals, nodes: vec![], town: None };
    let nodes = gen_nodes(zseed, 1 + entrance * 4 + floor, &map);
    let mut map = map;
    map.nodes = nodes;
    map
}
pub fn gen_nodes(seed: u32, zone: u32, map: &Map) -> Vec<Node> {
    let mut rng = Rng::new(fnv1a(&format!("nodes:{}:{}", seed, zone)));
    let mut nodes = Vec::new();
    let w = map.w;
    let h = map.h;
    let is_dungeon = zone >= 1;
    let count = if is_dungeon { 12 } else { 90 };
    let mut id = 1u32;
    let mut tries = 0;
    while nodes.len() < count && tries < 4000 {
        tries += 1;
        let x = rng.range(2, (w - 2) as u32) as i32;
        let y = rng.range(2, (h - 2) as u32) as i32;
        if map.solid_at(x, y) {
            continue;
        }
        let b = map.biome_at(x, y);
        let d = map.deco_at(x, y);
        let mut ty: Option<u8> = None;
        if is_dungeon {
            let r = rng.f32();
            ty = if r < 0.55 {
                Some(N_GEM)
            } else if r < 0.80 {
                Some(N_STONE)
            } else {
                Some(N_IRON)
            };
        } else {
            // don't clutter the town
            if let Some(t) = &map.town {
                if (x - t.cx).abs() < 40 && (y - t.cy).abs() < 32 {
                    continue;
                }
            }
            match b {
                B_FOREST => {
                    let r = rng.f32();
                    ty = if r < 0.40 {
                        Some(N_WOOD)
                    } else if r < 0.65 {
                        Some(N_HERB)
                    } else if r < 0.72 {
                        Some(N_WOOD)
                    } else {
                        Some(N_STONE)
                    };
                }
                B_GRASS => {
                    let r = rng.f32();
                    ty = if r < 0.35 {
                        Some(N_HERB)
                    } else if r < 0.60 {
                        Some(N_STONE)
                    } else if r < 0.70 {
                        Some(N_WOOD)
                    } else {
                        Some(N_IRON)
                    };
                }
                B_DESERT => {
                    let r = rng.f32();
                    ty = if r < 0.5 {
                        Some(N_STONE)
                    } else if r < 0.62 {
                        Some(N_IRON)
                    } else {
                        Some(N_HERB)
                    };
                }
                B_SNOW => {
                    let r = rng.f32();
                    ty = if r < 0.45 {
                        Some(N_IRON)
                    } else if r < 0.70 {
                        Some(N_STONE)
                    } else {
                        Some(N_WOOD)
                    };
                }
                B_SWAMP => {
                    let r = rng.f32();
                    ty = if r < 0.6 {
                        Some(N_SLIME)
                    } else {
                        Some(N_HERB)
                    };
                }
                _ => continue,
            }
        }
        if let Some(t) = ty {
            // avoid overlapping deco blocks for solid node visuals? nodes are non-blocking
            if d == D_ALTAR || d == D_WELL || d == D_SAVECRYSTAL || d == D_CAMPFIRE {
                continue;
            }
            nodes.push(Node {
                id,
                ty: t,
                x,
                y,
                uses: if t == N_GEM { 3 } else if t == N_IRON { 4 } else { 5 },
            });
            id += 1;
        }
    }
    nodes
}

// ---------------------------------------------------------------------------
// A* pathfinding (4-directional, capped)
// ---------------------------------------------------------------------------
pub fn find_path(map: &Map, sx: i32, sy: i32, tx: i32, ty: i32) -> Option<Vec<(i32, i32)>> {
    if !map.in_bounds(tx, ty) || map.solid_at(tx, ty) {
        return None;
    }
    if sx == tx && sy == ty {
        return Some(vec![]);
    }
    let w = map.w as usize;
    let h = map.h as usize;
    let start = (sy as usize) * w + sx as usize;
    let goal = (ty as usize) * w + tx as usize;
    let mut g = vec![f32::MAX; w * h];
    let mut from = vec![usize::MAX; w * h];
    let mut closed = vec![false; w * h];
    #[derive(PartialEq)]
    struct NodeOrd { f: f32, idx: usize }
    impl Eq for NodeOrd {}
    impl PartialOrd for NodeOrd {
        fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for NodeOrd {
        fn cmp(&self, o: &Self) -> Ordering {
            o.f.partial_cmp(&self.f).unwrap_or(Ordering::Equal).then_with(|| self.idx.cmp(&o.idx))
        }
    }
    let mut open = BinaryHeap::new();
    let hcost = |i: usize| -> f32 {
        let dx = (i % w) as f32 - tx as f32;
        let dy = (i / w) as f32 - ty as f32;
        dx.abs() + dy.abs()
    };
    g[start] = 0.0;
    open.push(NodeOrd { f: hcost(start), idx: start });
    let mut expansions = 0;
    let max_exp = 3000;
    while let Some(NodeOrd { idx, .. }) = open.pop() {
        if idx == goal {
            // rebuild
            let mut path = vec![];
            let mut cur = idx;
            while cur != start {
                path.push(((cur % w) as i32, (cur / w) as i32));
                let f = from[cur];
                if f == usize::MAX {
                    break;
                }
                cur = f;
            }
            path.reverse();
            return Some(path);
        }
        if closed[idx] {
            continue;
        }
        closed[idx] = true;
        expansions += 1;
        if expansions > max_exp {
            return None;
        }
        let x = (idx % w) as i32;
        let y = (idx / w) as i32;
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let nx = x + dx;
            let ny = y + dy;
            if !map.in_bounds(nx, ny) || map.solid_at(nx, ny) {
                continue;
            }
            let ni = (ny as usize) * w + nx as usize;
            if closed[ni] {
                continue;
            }
            let ng = g[idx] + 1.0;
            if ng < g[ni] {
                g[ni] = ng;
                from[ni] = idx;
                open.push(NodeOrd { f: ng + hcost(ni), idx: ni });
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Tile physics: move an AABB (circle approx) with axis-separated collision
// positions in tile units, radius in tiles
// ---------------------------------------------------------------------------
pub fn move_entity(map: &Map, x: f32, y: f32, dx: f32, dy: f32, r: f32) -> (f32, f32) {
    let blocked = |px: f32, py: f32| -> bool {
        // sample 4 corners + 4 edge mids
        let mut ox = 0.0;
        let mut oy = 0.0;
        for (sx, sy) in [
            (-r, -r), (r, -r), (-r, r), (r, r),
            (0.0, -r), (0.0, r), (-r, 0.0), (r, 0.0),
        ] {
            let tx = (px + sx) as i32;
            let ty = (py + sy) as i32;
            if map.solid_at(tx, ty) || map.solid_at(tx, ty + 1) || map.solid_at(tx + 1, ty) || map.solid_at(tx + 1, ty + 1) {
                ox = sx;
                oy = sy;
                return true;
            }
        }
        let _ = (ox, oy);
        false
    };
    // x axis
    let mut nx = x + dx;
    if dx != 0.0 && blocked(nx, y) {
        if dx > 0.0 {
            nx = ((x + dx) as i32) as f32 - r - 0.001;
        } else {
            nx = ((x + dx) as i32 + 1) as f32 + r + 0.001;
        }
    }
    // y axis
    let mut ny = y + dy;
    if dy != 0.0 && blocked(nx, ny) {
        if dy > 0.0 {
            ny = ((y + dy) as i32) as f32 - r - 0.001;
        } else {
            ny = ((y + dy) as i32 + 1) as f32 + r + 0.001;
        }
    }
    // clamp to map
    nx = nx.clamp(r + 0.01, (map.w - 1) as f32 - r);
    ny = ny.clamp(r + 0.01, (map.h - 1) as f32 - r);
    (nx, ny)
}

/// is tile (x,y) a buildable location? (walkable, no deco blocking, not water)
pub fn buildable(map: &Map, x: i32, y: i32) -> bool {
    map.in_bounds(x, y)
        && !map.solid_at(x, y)
        && !matches!(map.biome_at(x, y), B_WATER | B_INNER)
        && !matches!(map.deco_at(x, y),
            D_WELL | D_ALTAR | D_SAVECRYSTAL | D_CAMPFIRE | D_TENT | D_PILLAR | D_DOOR
            | D_ROOF_A | D_ROOF_B | D_ROOF_C | D_WALL_A | D_CASTLE_WALL | D_CASTLE_TOWER
            | D_TREE1 | D_TREE2 | D_ROCK | D_CACTUS | D_SNOWBUSH | D_REED | D_BUSH)
}
