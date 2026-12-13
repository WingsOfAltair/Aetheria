//! LEVEL EDITOR — persistence layer for editable levels.
//!
//! Every level (17 zones: overworld + 4 dungeons x 4 floors) starts as the
//! deterministic map generated from the world seed ("the provided levels").
//! Edits made in-game (GM level editor) or via the `leveltool` CLI are stored
//! in SQLite as a DELTA against that generated baseline, so:
//!   * unedited levels stay 100% procedural (zero storage),
//!   * a level can always be reverted ("reset to generated"),
//!   * storage is tiny (only changed tiles + object layouts).
//!
//! Tables: level_tiles, level_nodes, level_portals, level_town, level_meta.

use lf_db::{Db, Value};
use lf_world::{gen_dungeon, gen_nodes, gen_overworld, Map, Portal};
use crate::sim::{WorldSim, ZoneNode};

/// the pristine (unmodified) level for a zone, exactly as `WorldSim::new` builds it
pub fn pristine_zone(seed: u32, zone: u32) -> Map {
    if zone == 0 {
        gen_overworld(seed)
    } else {
        gen_dungeon(seed, (zone - 1) / 4, (zone - 1) % 4)
    }
}

/// (x, y, biome, solid, deco) for every tile that differs from the pristine level
pub fn tile_diffs(seed: u32, zone: u32, map: &Map) -> Vec<(i32, i32, u8, u8, u8)> {
    let p = pristine_zone(seed, zone);
    let mut out = Vec::new();
    for y in 0..map.h {
        for x in 0..map.w {
            let i = x as usize * map.h as usize + y as usize;
            if i >= map.biome.len() {
                continue;
            }
            if map.biome[i] != p.biome[i] || map.solid[i] != p.solid[i] || map.deco[i] != p.deco[i] {
                out.push((x, y, map.biome[i], map.solid[i], map.deco[i]));
            }
        }
    }
    out
}

/// nodes of a zone, keyed by their generation id (stable per seed)
fn node_ids(zone: u32, sim: &WorldSim) -> Vec<(u32, u8, i32, i32)> {
    sim.nodes
        .iter()
        .filter(|n| n.zone == zone)
        .map(|n| (n.id - 5000 - zone * 1000, n.ty, n.x, n.y))
        .collect()
}

fn pristine_nodes(seed: u32, zone: u32) -> Vec<(u32, u8, i32, i32)> {
    let m = pristine_zone(seed, zone);
    gen_nodes(seed, zone, &m)
        .into_iter()
        .map(|n| (n.id, n.ty, n.x, n.y))
        .collect()
}

const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS level_tiles(
        world TEXT, zone INTEGER, x INTEGER, y INTEGER,
        biome INTEGER, solid INTEGER, deco INTEGER,
        PRIMARY KEY(world, zone, x, y))",
    "CREATE TABLE IF NOT EXISTS level_nodes(
        world TEXT, zone INTEGER, nid INTEGER, ty INTEGER, x INTEGER, y INTEGER,
        PRIMARY KEY(world, zone, nid))",
    "CREATE TABLE IF NOT EXISTS level_portals(
        world TEXT, zone INTEGER, idx INTEGER, x INTEGER, y INTEGER, target INTEGER,
        PRIMARY KEY(world, zone, idx))",
    "CREATE TABLE IF NOT EXISTS level_town(
        world TEXT, zone INTEGER, k INTEGER, a INTEGER, b INTEGER,
        PRIMARY KEY(world, zone, k))",
    "CREATE TABLE IF NOT EXISTS level_meta(
        world TEXT, zone INTEGER, edited INTEGER, n_tiles INTEGER, updated_at INTEGER,
        PRIMARY KEY(world, zone))",
];

pub struct LevelStore {
    db: Db,
    pub world: String,
}

impl LevelStore {
    pub fn open(world: &str, path: &str) -> Result<Self, String> {
        let db = Db::open(path)?;
        for s in SCHEMA {
            db.execute(s)?;
        }
        Ok(LevelStore { db, world: world.to_string() })
    }

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn has_rows(&self, table: &str, zone: u32) -> bool {
        let sql = format!(
            "SELECT 1 FROM {} WHERE world=? AND zone=? LIMIT 1",
            table
        );
        self.db
            .exec(&sql, &[Value::Text(self.world.clone()), Value::Int(zone as i64)])
            .map(|r| r.is_some())
            .unwrap_or(false)
    }

    /// persist the current in-memory zone as the stored level (full rewrite
    /// of that zone's diff rows). Returns the number of edited tiles.
    pub fn save_zone(&self, sim: &WorldSim, zone: u32) -> Result<u32, String> {
        let w = &self.world;
        let db = &self.db;
        let map = &sim.zones[zone as usize];

        // ---- tiles (diff vs pristine)
        db.exec(
            "DELETE FROM level_tiles WHERE world=? AND zone=?",
            &[Value::Text(w.clone()), Value::Int(zone as i64)],
        )?;
        let diffs = tile_diffs(sim.seed, zone, map);
        for (x, y, b, s, d) in &diffs {
            db.exec(
                "INSERT INTO level_tiles(world,zone,x,y,biome,solid,deco) VALUES(?,?,?,?,?,?,?)",
                &[
                    Value::Text(w.clone()),
                    Value::Int(zone as i64),
                    Value::Int(*x as i64),
                    Value::Int(*y as i64),
                    Value::Int(*b as i64),
                    Value::Int(*s as i64),
                    Value::Int(*d as i64),
                ],
            )?;
        }

        // ---- nodes (only if the layout differs from generated)
        db.exec(
            "DELETE FROM level_nodes WHERE world=? AND zone=?",
            &[Value::Text(w.clone()), Value::Int(zone as i64)],
        )?;
        let cur = node_ids(zone, sim);
        let pri = pristine_nodes(sim.seed, zone);
        if cur != pri {
            for (nid, ty, x, y) in &cur {
                db.exec(
                    "INSERT INTO level_nodes(world,zone,nid,ty,x,y) VALUES(?,?,?,?,?,?)",
                    &[
                        Value::Text(w.clone()),
                        Value::Int(zone as i64),
                        Value::Int(*nid as i64),
                        Value::Int(*ty as i64),
                        Value::Int(*x as i64),
                        Value::Int(*y as i64),
                    ],
                )?;
            }
        }

        // ---- portals (only if they differ)
        db.exec(
            "DELETE FROM level_portals WHERE world=? AND zone=?",
            &[Value::Text(w.clone()), Value::Int(zone as i64)],
        )?;
        let pm = pristine_zone(sim.seed, zone);
        if map.portals != pm.portals {
            for (i, p) in map.portals.iter().enumerate() {
                db.exec(
                    "INSERT INTO level_portals(world,zone,idx,x,y,target) VALUES(?,?,?,?,?,?)",
                    &[
                        Value::Text(w.clone()),
                        Value::Int(zone as i64),
                        Value::Int(i as i64),
                        Value::Int(p.x as i64),
                        Value::Int(p.y as i64),
                        Value::Int(p.target as i64),
                    ],
                )?;
            }
        }

        // ---- town layout (only if it differs)
        db.exec(
            "DELETE FROM level_town WHERE world=? AND zone=?",
            &[Value::Text(w.clone()), Value::Int(zone as i64)],
        )?;
        if zone == 0 {
            if let (Some(t), Some(pt)) = (map.town.as_ref(), pm.town.as_ref()) {
                let t = *t;
                let pt = *pt;
                let same = t.save_camp == pt.save_camp
                    && t.castle_gate == pt.castle_gate
                    && t.throne == pt.throne
                    && t.arena_center == pt.arena_center
                    && t.arena_r == pt.arena_r;
                if !same {
                    for (k, a, b) in [
                        (0i64, t.save_camp.0 as i64, t.save_camp.1 as i64),
                        (1, t.castle_gate.0 as i64, t.castle_gate.1 as i64),
                        (2, t.throne.0 as i64, t.throne.1 as i64),
                        (3, t.arena_center.0 as i64, t.arena_center.1 as i64),
                        (4, t.arena_r as i64, 0),
                    ]
                    .into_iter()
                    {
                        db.exec(
                            "INSERT INTO level_town(world,zone,k,a,b) VALUES(?,?,?,?,?)",
                            &[
                                Value::Text(w.clone()),
                                Value::Int(zone as i64),
                                Value::Int(k),
                                Value::Int(a),
                                Value::Int(b),
                            ],
                        )?;
                    }
                }
            }
        }

        // ---- meta
        db.exec(
            "DELETE FROM level_meta WHERE world=? AND zone=?",
            &[Value::Text(w.clone()), Value::Int(zone as i64)],
        )?;
        db.exec(
            "INSERT INTO level_meta(world,zone,edited,n_tiles,updated_at) VALUES(?,?,?,?,?)",
            &[
                Value::Text(w.clone()),
                Value::Int(zone as i64),
                Value::Int(1),
                Value::Int(diffs.len() as i64),
                Value::Int(Self::now()),
            ],
        )?;
        Ok(diffs.len() as u32)
    }

    /// apply stored edits to a freshly generated zone. True if edits existed.
    pub fn load_zone(&self, sim: &mut WorldSim, zone: u32) -> Result<bool, String> {
        let w = &self.world;
        let db = &self.db;
        let edited = db.exec(
            "SELECT edited FROM level_meta WHERE world=? AND zone=?",
            &[Value::Text(w.clone()), Value::Int(zone as i64)],
        )?;
        if !edited.map(|r| r.get(0).as_i64() != 0).unwrap_or(false) {
            return Ok(false);
        }

        // tiles
        let sql = format!(
            "SELECT x,y,biome,solid,deco FROM level_tiles WHERE world=? AND zone=?",
        );
        for r in db.query_exec(&sql, &[Value::Text(w.clone()), Value::Int(zone as i64)])? {
            let (x, y) = (r.get(0).as_i64() as i32, r.get(1).as_i64() as i32);
            let (b, s, d) = (r.get(2).as_i64() as u8, r.get(3).as_i64() as u8, r.get(4).as_i64() as u8);
            if let Some(ix) = sim.zones[zone as usize].idx(x, y) {
                sim.zones[zone as usize].biome[ix] = b;
                sim.zones[zone as usize].solid[ix] = s;
                sim.zones[zone as usize].deco[ix] = d;
            }
        }

        // nodes
        let sql = format!(
            "SELECT nid,ty,x,y FROM level_nodes WHERE world=? AND zone=?"
        );
        let rows: Vec<lf_db::Row> = db.query_exec(&sql, &[Value::Text(w.clone()), Value::Int(zone as i64)])?;
        if !rows.is_empty() {
            sim.nodes.retain(|n| n.zone != zone);
            for r in rows {
                let nid = r.get(0).as_i64() as u32;
                sim.nodes.push(ZoneNode {
                    id: 5000 + zone * 1000 + nid,
                    zone,
                    ty: r.get(1).as_i64() as u8,
                    x: r.get(2).as_i64() as i32,
                    y: r.get(3).as_i64() as i32,
                    uses: 3 + (nid % 3),
                    respawn_t: 0.0,
                });
            }
        }

        // portals
        let sql = format!(
            "SELECT x,y,target FROM level_portals WHERE world=? AND zone=? ORDER BY idx"
        );
        let rows: Vec<lf_db::Row> = db.query_exec(&sql, &[Value::Text(w.clone()), Value::Int(zone as i64)])?;
        if !rows.is_empty() {
            sim.zones[zone as usize].portals = rows
                .into_iter()
                .map(|r| Portal {
                    x: r.get(0).as_i64() as i32,
                    y: r.get(1).as_i64() as i32,
                    target: r.get(2).as_i64() as u32,
                })
                .collect();
        }

        // town layout
        let sql = format!(
            "SELECT k,a,b FROM level_town WHERE world=? AND zone=?"
        );
        for r in db.query_exec(&sql, &[Value::Text(w.clone()), Value::Int(zone as i64)])? {
            let k = r.get(0).as_i64();
            let a = r.get(1).as_i64() as i32;
            let b = r.get(2).as_i64() as i32;
            if let Some(t) = sim.zones[zone as usize].town.as_mut() {
                match k {
                    0 => t.save_camp = (a, b),
                    1 => t.castle_gate = (a, b),
                    2 => t.throne = (a, b),
                    3 => t.arena_center = (a, b),
                    4 => t.arena_r = a,
                    _ => {}
                }
            }
        }
        Ok(true)
    }

    /// load all edited zones; returns how many zones were modified
    pub fn load_all(&self, sim: &mut WorldSim) -> Result<u32, String> {
        let mut n = 0;
        for z in 0..sim.zones.len() as u32 {
            if self.load_zone(sim, z)? {
                n += 1;
            }
        }
        Ok(n)
    }

    /// revert a zone to its generated state (clears all stored edits)
    pub fn reset_zone(&self, zone: u32) -> Result<(), String> {
        let db = &self.db;
        for t in ["level_tiles", "level_nodes", "level_portals", "level_town", "level_meta"] {
            db.exec(
                &format!("DELETE FROM {} WHERE world=? AND zone=?", t),
                &[Value::Text(self.world.clone()), Value::Int(zone as i64)],
            )?;
        }
        Ok(())
    }

    /// (zone, edited, tile-diff count, updated_at)
    pub fn status(&self) -> Result<Vec<(u32, bool, u32, i64)>, String> {
        let mut out = Vec::new();
        let sql = format!(
            "SELECT zone,edited,n_tiles,updated_at FROM level_meta WHERE world={} ORDER BY zone",
            q(&self.world)
        );
        for r in self.db.query(&sql)? {
            out.push((
                r.get(0).as_i64() as u32,
                r.get(1).as_i64() != 0,
                r.get(2).as_i64() as u32,
                r.get(3).as_i64(),
            ));
        }
        Ok(out)
    }

    pub fn has_edits(&self, zone: u32) -> bool {
        self.has_rows("level_meta", zone)
    }
}

fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

// ---------------------------------------------------------------------------
// In-game editor actions (GM only)
// ---------------------------------------------------------------------------
fn gm_only(sim: &mut WorldSim, gm: bool) -> bool {
    if gm {
        true
    } else {
        sim.ev(crate::events::SimEvent::System {
            text: "Only GMs can edit levels. Use the GM level editor.".into(),
        });
        false
    }
}

/// paint one tile (biome/solid/deco) in the given zone
pub fn edit_tile(sim: &mut WorldSim, gm: bool, zone: u32, x: i32, y: i32, biome: u8, solid: u8, deco: u8) {
    if !gm_only(sim, gm) || zone as usize >= sim.zones.len() {
        return;
    }
    let m = &mut sim.zones[zone as usize];
    if x < 0 || y < 0 || x >= m.w || y >= m.h {
        return;
    }
    let i = m.idx(x, y).unwrap();
    m.biome[i] = biome;
    m.solid[i] = solid;
    m.deco[i] = deco;
}

/// place or remove a resource node at a tile (255 = remove)
pub fn edit_node(sim: &mut WorldSim, gm: bool, zone: u32, x: i32, y: i32, ty: u8) {
    if !gm_only(sim, gm) || zone as usize >= sim.zones.len() {
        return;
    }
    if ty == 255 {
        sim.nodes.retain(|n| !(n.zone == zone && n.x == x && n.y == y));
        return;
    }
    if sim.nodes.iter().any(|n| n.zone == zone && n.x == x && n.y == y) {
        return; // one node per tile
    }
    if sim.zones[zone as usize].solid_at(x, y) {
        return; // no nodes in solid ground
    }
    let id = sim.next_id;
    sim.next_id += 1;
    sim.nodes.push(ZoneNode { id, zone, ty, x, y, uses: 3, respawn_t: 0.0 });
}

/// move the save camp (zone 0 only)
pub fn edit_camp(sim: &mut WorldSim, gm: bool, zone: u32, x: i32, y: i32) {
    if !gm_only(sim, gm) || zone != 0 {
        return;
    }
    let (w, h) = (sim.zones[0].w, sim.zones[0].h);
    if let Some(t) = sim.zones[0].town.as_mut() {
        if x >= 0 && y >= 0 && x < w && y < h {
            t.save_camp = (x, y);
        }
    }
}

/// add or move a portal (u32::MAX target = remove the portal at that tile)
pub fn edit_portal(sim: &mut WorldSim, gm: bool, zone: u32, x: i32, y: i32, target: u32) {
    if !gm_only(sim, gm) || zone as usize >= sim.zones.len() {
        return;
    }
    let zones_len = sim.zones.len();
    let m = &mut sim.zones[zone as usize];
    if x < 0 || y < 0 || x >= m.w || y >= m.h {
        return;
    }
    if target == u32::MAX {
        m.portals.retain(|pt| !(pt.x == x && pt.y == y));
        return;
    }
    if target as usize >= zones_len {
        return;
    }
    if let Some(pt) = m.portals.iter_mut().find(|pt| pt.x == x && pt.y == y) {
        pt.target = target;
    } else {
        m.portals.push(Portal { x, y, target });
    }
}

/// persist the GM's in-memory zone to the level DB
pub fn edit_commit(sim: &mut WorldSim, gm: bool, zone: u32) {
    if !gm_only(sim, gm) {
        return;
    }
    match sim.save_level_zone(zone) {
        Ok(n) => {
            sim.ev(crate::events::SimEvent::Gm {
                text: format!("Level {} saved to the database ({} edited tiles).", zone, n),
            });
        }
        Err(e) => {
            sim.ev(crate::events::SimEvent::System {
                text: format!("Level save failed: {}", e),
            });
        }
    }
}

/// revert the GM's zone to its generated state (in memory + DB)
pub fn edit_reset(sim: &mut WorldSim, gm: bool, zone: u32) {
    if !gm_only(sim, gm) {
        return;
    }
    match sim.reset_level_zone(zone) {
        Ok(_) => {
            sim.ev(crate::events::SimEvent::Gm {
                text: format!("Level {} reset to the generated baseline.", zone),
            });
        }
        Err(e) => {
            sim.ev(crate::events::SimEvent::System {
                text: format!("Level reset failed: {}", e),
            });
        }
    }
}
