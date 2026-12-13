//! ============================================================================
//! leveltool — Aetheria's command-line LEVEL EDITOR (desktop).
//!
//! Edits the 17 provided levels (1 overworld 320x224 + 4 dungeons x 4 floors
//! 96x72). Edits are stored in SQLite as a per-zone DELTA against the
//! deterministic seed-generated baseline (same code path as the in-game GM
//! editor: WorldSim + LevelStore), so CLI edits and in-game edits mix freely.
//!
//!   leveltool [--db PATH] [--world prime|ember|frost] [--seed N] [--save] <cmd>
//!
//! commands: status | list | show | diff | tile | paint | rect | fill |
//!           node | portal | camp | save | reset | edit <zone>
//!
//! `edit <zone>` starts an interactive terminal editor (ASCII viewport,
//! paint brush, node/portal/camp placement, save/reset).
//! ============================================================================
use std::io::{self, BufRead, Write};
use std::process::exit;

use lf_game::level::{LevelStore, tile_diffs};
use lf_game::sim::WorldSim;

const ZONE_COUNT: u32 = 17;

const BIOME_CH: [char; 12] = ['.', 'f', '.', ',', 's', '~', '/', 'p', 'o', 'S', 'A', 'i'];
const DECO_CH: [&str; 25] = [
    "", "t", "t", "r", "c", "s", "e", "f", "u", "n", "w", "w", "w", "W", "d", "x", "X", "o",
    "!", "%", "*", "|", "^", "+", ">",
];
const NODE_CH: [char; 6] = ['W', 'O', 'T', 'E', 'L', 'G'];
const NODE_NAMES: [&str; 6] = ["wood", "stone", "iron", "herb", "slime", "gem"];

#[derive(Clone)]
struct Opts {
    db: String,
    world: String,
    seed: Option<u32>,
    save: bool,
}

fn parse_args() -> (Opts, Vec<String>) {
    let mut o = Opts {
        db: "aetheria_levels.sqlite".to_string(),
        world: "prime".to_string(),
        seed: None,
        save: false,
    };
    let mut cmd = Vec::new();
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    while !a.is_empty() {
        let f = a.remove(0);
        match f.as_str() {
            "--db" => {
                o.db = a.first().cloned().unwrap_or_default();
            }
            "--world" => {
                o.world = a.first().cloned().unwrap_or_default();
            }
            "--seed" => {
                o.seed = a.first().and_then(|s| s.parse().ok());
            }
            "--save" => o.save = true,
            c => cmd.push(c.to_string()),
        }
    }
    (o, cmd)
}

fn world_seed(name: &str) -> u32 {
    match name {
        "ember" => 4242,
        "frost" => 9001,
        _ => 1337,
    }
}

fn zone_name(z: u32) -> String {
    if z == 0 {
        "Overworld".to_string()
    } else {
        let i = (z - 1) as usize;
        format!("Dungeon {} Floor {}", i / 4 + 1, i % 4 + 1)
    }
}

fn die(msg: &str) -> ! {
    eprintln!("leveltool: {}", msg);
    exit(1);
}

fn print_usage() {
    println!("leveltool — Aetheria level editor");
    println!();
    println!("usage: leveltool [--db PATH] [--world prime|ember|frost] [--seed N] [--save] <command>");
    println!();
    println!("  status                    sqlite + world info");
    println!("  list                      all zones + edit counts");
    println!("  show <zone> [x0 y0 w h]   ASCII render (default whole map)");
    println!("  diff <zone>               tiles that differ from procedural baseline");
    println!("  tile <zone> <x> <y>       tile info");
    println!("  paint <zone> <x> <y> <biome|solid|deco> <val>");
    println!("  rect  <zone> <x0> <y0> <x1> <y1> <biome|solid|deco> <val>");
    println!("  fill  <zone> <biome|solid|deco> <val>");
    println!("  node   <zone> <x> <y> <wood|stone|iron|herb|slime|gem|->");
    println!("  portal <zone> <x> <y> <target-zone|->");
    println!("  camp   <x> <y>            move save camp (zone 0)");
    println!("  save   <zone>             persist in-memory edits (or use --save)");
    println!("  reset  <zone>             revert zone to procedural generation");
    println!("  edit   <zone>             interactive terminal editor");
}

/// build a live sim: pristine zones + any stored editor deltas
fn build_sim(o: &Opts) -> WorldSim {
    let seed = o.seed.unwrap_or(world_seed(&o.world));
    let mut sim = WorldSim::new(seed, &o.world);
    // WorldSim::new already restores stored deltas when sqlite is available.
    let _ = &sim;
    sim
}

fn save_zone(sim: &mut WorldSim, zone: u32) {
    match sim.save_level_zone(zone) {
        Ok(n) => println!("saved zone {} ({}): {} tile(s) stored", zone, zone_name(zone), n),
        Err(e) => die(&format!("save failed: {}", e)),
    }
}

fn parse_field(s: &str) -> Option<&'static str> {
    match s {
        "biome" => Some("biome"),
        "solid" => Some("solid"),
        "deco" => Some("deco"),
        _ => None,
    }
}

fn apply_tile_field(sim: &mut WorldSim, zone: u32, x: i32, y: i32, field: &str, val: u8) -> bool {
    if zone >= ZONE_COUNT {
        return false;
    }
    let m = &mut sim.zones[zone as usize];
    if !m.in_bounds(x, y) {
        return false;
    }
    let i = (y * m.w + x) as usize;
    match field {
        "biome" => {
            if val > 11 {
                return false;
            }
            m.biome[i] = val;
        }
        "solid" => {
            m.solid[i] = if val > 0 { 1 } else { 0 };
            if m.solid[i] == 1 {
                m.deco[i] = 0;
            }
        }
        "deco" => {
            if val > 24 {
                return false;
            }
            m.deco[i] = val;
            if m.deco[i] != 0 {
                m.solid[i] = 0;
            }
        }
        _ => return false,
    }
    true
}

fn set_node(sim: &mut WorldSim, zone: u32, x: i32, y: i32, ty: Option<u8>) {
    if zone >= ZONE_COUNT {
        return;
    }
    sim.nodes.retain(|n| !(n.zone == zone && n.x == x && n.y == y));
    if let Some(t) = ty {
        let id = 5000 + zone * 1000 + 100 + ((x.wrapping_mul(131) + y.wrapping_mul(17)) as u32 % 900);
        sim.nodes.push(lf_game::sim::ZoneNode {
            id,
            zone,
            ty: t,
            x,
            y,
            uses: 3,
            respawn_t: 0.0,
        });
    }
}

fn set_portal(sim: &mut WorldSim, zone: u32, x: i32, y: i32, target: Option<u32>) {
    if zone >= ZONE_COUNT {
        return;
    }
    let m = &mut sim.zones[zone as usize];
    m.portals.retain(|p| !(p.x == x && p.y == y));
    if let Some(t) = target {
        if t < ZONE_COUNT {
            m.portals.push(lf_world::Portal { x, y, target: t });
        }
    }
}

// --------------------------------------------------------------------- render
fn tile_char(sim: &WorldSim, zone: u32, x: i32, y: i32) -> char {
    if zone >= ZONE_COUNT || !sim.zones[zone as usize].in_bounds(x, y) {
        return '?';
    }
    let m = &sim.zones[zone as usize];
    let i = (y * m.w + x) as usize;
    if m.solid[i] == 1 {
        return '#';
    }
    if let Some(n) = sim.nodes.iter().find(|n| n.zone == zone && n.x == x && n.y == y) {
        return NODE_CH[n.ty.min(5) as usize];
    }
    if m.portals.iter().any(|p| p.x == x && p.y == y) {
        return 'P';
    }
    if zone == 0 {
        if let Some(t) = m.town.as_ref() {
            if t.save_camp == (x, y) {
                return 'C';
            }
            if t.fountain == (x, y) {
                return 'F';
            }
            if t.castle_gate == (x, y) {
                return 'G';
            }
            if t.throne == (x, y) {
                return 'T';
            }
        }
    }
    if m.deco[i] != 0 {
        return DECO_CH[m.deco[i].min(24) as usize].chars().next().unwrap_or('.');
    }
    BIOME_CH[m.biome[i].min(11) as usize]
}

fn render(sim: &WorldSim, zone: u32, x0: i32, y0: i32, w: i32, h: i32, focus: Option<(i32, i32)>) {
    let m = &sim.zones[zone as usize];
    let x1 = (x0 + w - 1).min(m.w - 1);
    let y1 = (y0 + h - 1).min(m.h - 1);
    println!("{}  ({},{})-({},{}) [{}x{}]", zone_name(zone), x0, y0, x1, y1, x1 - x0 + 1, y1 - y0 + 1);
    // column ruler
    let mut row = "     ".to_string();
    for x in x0..=x1 {
        let c = if x % 50 == 0 { (x / 10) as u8 + b'0' } else if x % 10 == 0 { (x % 100 / 10) as u8 + b'0' } else { b' ' };
        row.push(c as char);
    }
    println!("{}", row);
    for y in y0..=y1 {
        let mut line = format!("{:4}: ", y);
        for x in x0..=x1 {
            let c = tile_char(sim, zone, x, y);
            line.push(if Some((x, y)) == focus { '@' } else { c });
        }
        println!("{}", line);
    }
    println!("legend: # solid  C camp  F fountain  G gate  T throne  P portal  W O T E L G nodes  t r c w x % * | ^ + > deco");
}

// ------------------------------------------------------------------- commands
fn cmd_status(o: &Opts) {
    match lf_db::available() {
        Some((path, ver)) => println!("sqlite: OK  {}  v{}", path, ver),
        None => println!("sqlite: NOT AVAILABLE — edits cannot persist"),
    }
    let seed = o.seed.unwrap_or(world_seed(&o.world));
    println!("world: {} (seed {})", o.world, seed);
    println!("db: {}", o.db);
    if let Ok(ls) = LevelStore::open(&o.world, &o.db) {
        match ls.status() {
            Ok(rows) => {
                if rows.is_empty() {
                    println!("edited zones: none (all procedural)");
                } else {
                    println!("edited zones:");
                    for (z, edited, n, at) in rows {
                        println!(
                            "  zone {:>2}  {:<18}  tile-diffs {:>3}  updated_at {}  {}",
                            z,
                            zone_name(z),
                            n,
                            at,
                            if edited { "edited" } else { "pristine" }
                        );
                    }
                }
            }
            Err(e) => println!("status failed: {e}"),
        }
    } else {
        println!("db: (none yet — created on first save)");
    }
}

fn cmd_list(o: &Opts) {
    let sim = build_sim(o);
    let edited: Vec<u32> = match LevelStore::open(&o.world, &o.db) {
        Ok(ls) => ls
            .status()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, e, ..)| *e)
            .map(|(z, ..)| z)
            .collect(),
        Err(_) => Vec::new(),
    };
    for z in 0..ZONE_COUNT {
        let m = &sim.zones[z as usize];
        let nodes = sim.nodes.iter().filter(|n| n.zone == z).count();
        let mark = if edited.contains(&z) { " [EDITED]" } else { "" };
        println!(
            "zone {:>2}  {:<16}  {:>3}x{:>3}   nodes {:>2}  portals {:>2}{}",
            z,
            zone_name(z),
            m.w,
            m.h,
            nodes,
            m.portals.len(),
            mark
        );
    }
}

fn cmd_show(o: &Opts, args: &[String]) {
    let zone: u32 = args.get(0).and_then(|s| s.parse().ok()).unwrap_or(0);
    if zone >= ZONE_COUNT {
        die("bad zone (0..16)");
    }
    let sim = build_sim(o);
    let m = &sim.zones[zone as usize];
    let (x0, y0, w, h) = if args.len() >= 5 {
        let x0: i32 = args[1].parse().unwrap_or(0);
        let y0: i32 = args[2].parse().unwrap_or(0);
        let w: i32 = args[3].parse().unwrap_or(m.w);
        let h: i32 = args[4].parse().unwrap_or(m.h);
        (x0, y0, w, h)
    } else {
        (0, 0, m.w, m.h)
    };
    render(&sim, zone, x0, y0, w, h, None);
}

fn cmd_diff(o: &Opts, args: &[String]) {
    let zone: u32 = args.get(0).and_then(|s| s.parse().ok()).unwrap_or(0);
    if zone >= ZONE_COUNT {
        die("bad zone (0..16)");
    }
    let sim = build_sim(o);
    let seed = o.seed.unwrap_or(world_seed(&o.world));
    let diffs = tile_diffs(seed, zone, &sim.zones[zone as usize]);
    if diffs.is_empty() {
        println!("zone {} matches the procedural baseline (no stored edits)", zone);
    } else {
        println!("zone {}: {} tile(s) differ from baseline", zone, diffs.len());
        for (x, y, b, s, d) in diffs.iter().take(200) {
            println!("  ({:>3},{:>3}) biome {} solid {} deco {}", x, y, b, s, d);
        }
        if diffs.len() > 200 {
            println!("  ... {} more", diffs.len() - 200);
        }
    }
}

fn cmd_tile(o: &Opts, args: &[String]) {
    let (zone, x, y) = match (args.get(0), args.get(1), args.get(2)) {
        (Some(z), Some(x), Some(y)) => (
            z.parse().unwrap_or(0),
            x.parse().unwrap_or(0),
            y.parse().unwrap_or(0),
        ),
        _ => die("usage: tile <zone> <x> <y>"),
    };
    if zone >= ZONE_COUNT {
        die("bad zone");
    }
    let sim = build_sim(o);
    let m = &sim.zones[zone as usize];
    if !m.in_bounds(x, y) {
        die("out of bounds");
    }
    let i = (y * m.w + x) as usize;
    let node = sim.nodes.iter().find(|n| n.zone == zone && n.x == x && n.y == y);
    let portal = m.portals.iter().find(|p| p.x == x && p.y == y);
    println!(
        "tile ({},{}) zone {}: biome={} solid={} deco={} node={} portal={}",
        x,
        y,
        zone,
        m.biome[i],
        m.solid[i],
        m.deco[i],
        node.map(|n| NODE_NAMES[n.ty.min(5) as usize].to_string()).unwrap_or_else(|| "-".into()),
        portal.map(|p| p.target.to_string()).unwrap_or_else(|| "-".into()),
    );
}

fn cmd_paint(o: &Opts, args: &[String]) {
    if args.len() < 5 {
        die("usage: paint <zone> <x> <y> <biome|solid|deco> <val>");
    }
    let zone: u32 = args[0].parse().unwrap_or(0);
    let x: i32 = args[1].parse().unwrap_or(0);
    let y: i32 = args[2].parse().unwrap_or(0);
    let field = parse_field(&args[3]).unwrap_or_else(|| die("field: biome|solid|deco"));
    let val: u8 = args[4].parse().unwrap_or(0);
    if zone >= ZONE_COUNT {
        die("bad zone");
    }
    let mut sim = build_sim(o);
    if !apply_tile_field(&mut sim, zone, x, y, field, val) {
        die("tile out of bounds or invalid value");
    }
    if o.save {
        save_zone(&mut sim, zone);
    } else {
        println!("(not saved — re-run with --save, or use 'save {}')", zone);
    }
}

fn paint_cmd(sim: &mut WorldSim, zone: u32, x: i32, y: i32, field: &str, val: u8) -> bool {
    apply_tile_field(sim, zone, x, y, field, val)
}

fn cmd_rect(o: &Opts, args: &[String]) {
    let n = 7;
    if args.len() < n {
        die("usage: rect <zone> <x0> <y0> <x1> <y1> <biome|solid|deco> <val>");
    }
    let zone: u32 = args[0].parse().unwrap_or(0);
    let x0: i32 = args[1].parse().unwrap_or(0);
    let y0: i32 = args[2].parse().unwrap_or(0);
    let x1: i32 = args[3].parse().unwrap_or(0);
    let y1: i32 = args[4].parse().unwrap_or(0);
    let field = parse_field(&args[5]).unwrap_or_else(|| die("field: biome|solid|deco"));
    let val: u8 = args[6].parse().unwrap_or(0);
    if zone >= ZONE_COUNT {
        die("bad zone");
    }
    let mut sim = build_sim(o);
    let mut cnt = 0;
    for y in y0.min(y1)..=y0.max(y1) {
        for x in x0.min(x1)..=x0.max(x1) {
            if apply_tile_field(&mut sim, zone, x, y, field, val) {
                cnt += 1;
            }
        }
    }
    println!("painted {} tile(s)", cnt);
    if o.save {
        save_zone(&mut sim, zone);
    } else {
        println!("(not saved — re-run with --save, or use 'save {}')", zone);
    }
}

fn cmd_fill(o: &Opts, args: &[String]) {
    if args.len() < 4 {
        die("usage: fill <zone> <biome|solid|deco> <val>");
    }
    let zone: u32 = args[0].parse().unwrap_or(0);
    let field = parse_field(&args[1]).unwrap_or_else(|| die("field: biome|solid|deco"));
    let val: u8 = args[2].parse().unwrap_or(0);
    if zone >= ZONE_COUNT {
        die("bad zone");
    }
    let mut sim = build_sim(o);
    let (mw, mh) = { let m = &sim.zones[zone as usize]; (m.w, m.h) };
    let mut cnt = 0;
    for y in 0..mh {
        for x in 0..mw {
            if apply_tile_field(&mut sim, zone, x, y, field, val) {
                cnt += 1;
            }
        }
    }
    println!("filled {} tile(s)", cnt);
    if o.save {
        save_zone(&mut sim, zone);
    } else {
        println!("(not saved — re-run with --save, or use 'save {}')", zone);
    }
}

fn cmd_node(o: &Opts, args: &[String]) {
    if args.len() < 4 {
        die("usage: node <zone> <x> <y> <wood|stone|iron|herb|slime|gem|->");
    }
    let zone: u32 = args[0].parse().unwrap_or(0);
    let x: i32 = args[1].parse().unwrap_or(0);
    let y: i32 = args[2].parse().unwrap_or(0);
    let ty = if args[3] == "-" {
        None
    } else {
        NODE_NAMES.iter().position(|n| *n == args[3]).map(|i| i as u8)
    };
    let mut sim = build_sim(o);
    set_node(&mut sim, zone, x, y, ty);
    if o.save {
        save_zone(&mut sim, zone);
    } else {
        println!("(not saved — re-run with --save, or use 'save {}')", zone);
    }
}

fn cmd_portal(o: &Opts, args: &[String]) {
    if args.len() < 4 {
        die("usage: portal <zone> <x> <y> <target-zone|->");
    }
    let zone: u32 = args[0].parse().unwrap_or(0);
    let x: i32 = args[1].parse().unwrap_or(0);
    let y: i32 = args[2].parse().unwrap_or(0);
    let target = if args[3] == "-" {
        None
    } else {
        Some(args[3].parse().unwrap_or(u32::MAX))
    };
    let mut sim = build_sim(o);
    set_portal(&mut sim, zone, x, y, target);
    if o.save {
        save_zone(&mut sim, zone);
    } else {
        println!("(not saved — re-run with --save, or use 'save {}')", zone);
    }
}

fn cmd_camp(o: &Opts, args: &[String]) {
    if args.len() < 2 {
        die("usage: camp <x> <y>  (zone 0 only)");
    }
    let x: i32 = args[0].parse().unwrap_or(0);
    let y: i32 = args[1].parse().unwrap_or(0);
    let mut sim = build_sim(o);
    match sim.zones[0].town.as_mut() {
        Some(t) => {
            t.save_camp = (x, y);
            if o.save {
                save_zone(&mut sim, 0);
            } else {
                println!("(not saved — re-run with --save, or use 'save 0')");
            }
        }
        None => die("no town layout"),
    }
}

fn cmd_save(o: &Opts, args: &[String]) {
    let zone: u32 = args.get(0).and_then(|s| s.parse().ok()).unwrap_or(0);
    if zone >= ZONE_COUNT {
        die("bad zone");
    }
    let mut sim = build_sim(o);
    save_zone(&mut sim, zone);
}

fn cmd_reset(o: &Opts, args: &[String]) {
    let zone: u32 = args.get(0).and_then(|s| s.parse().ok()).unwrap_or(0);
    if zone >= ZONE_COUNT {
        die("bad zone");
    }
    let mut sim = build_sim(o);
    match sim.reset_level_zone(zone) {
        Ok(()) => println!("zone {} ({}) reverted to procedural generation", zone, zone_name(zone)),
        Err(e) => die(&format!("reset failed: {}", e)),
    }
    let _ = o;
}

// ----------------------------------------------------------------- interactive
struct Edit {
    sim: WorldSim,
    zone: u32,
    fx: i32,
    fy: i32,
    field: &'static str,
    val: u8,
    radius: u32,
    o: Opts,
}

impl Edit {
    fn new(zone: u32, o: Opts) -> Self {
        let sim = build_sim(&o);
        let (mw, mh) = { let m = &sim.zones[zone as usize]; (m.w, m.h) };
        Edit {
            sim,
            zone,
            fx: mw / 2,
            fy: mh / 2,
            field: "biome",
            val: 0,
            radius: 0,
            o,
        }
    }
    fn view_w(&self) -> i32 {
        self.sim.zones[self.zone as usize].w.min(60)
    }
    fn view_h(&self) -> i32 {
        self.sim.zones[self.zone as usize].h.min(32)
    }
    fn render(&self) {
        let w = self.view_w();
        let h = self.view_h();
        let x0 = (self.fx - w / 2).max(0);
        let y0 = (self.fy - h / 2).max(0);
        render(&self.sim, self.zone, x0, y0, w, h, Some((self.fx, self.fy)));
        println!(
            "brush: {}={} r={}   [set|paint|node|portal|camp|goto|zones|show|save|reset|help|quit]",
            self.field, self.val, self.radius
        );
    }
    fn paint_at(&mut self, x: i32, y: i32) {
        let r = self.radius as i32;
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy > r * r {
                    continue;
                }
                paint_cmd(&mut self.sim, self.zone, x + dx, y + dy, self.field, self.val);
            }
        }
    }
    fn do_paint(&mut self, x: i32, y: i32) {
        self.paint_at(x, y);
        self.render();
    }
    fn zones(&self) {
        for z in 0..ZONE_COUNT {
            println!("  {:>2}  {}", z, zone_name(z));
        }
    }
    fn run(&mut self) -> i32 {
        let stdin = io::stdin();
        let mut line = String::new();
        loop {
            self.render();
            print!("{}> ", zone_name(self.zone));
            io::stdout().flush().ok();
            line.clear();
            if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
                return 0;
            }
            let t: Vec<&str> = line.trim().split_whitespace().collect();
            if t.is_empty() {
                continue;
            }
            match t[0] {
                "help" => {
                    println!("  goto <x> <y>      move focus (@)");
                    println!("  set <biome|solid|deco> <val>   choose brush (biome 0-11, solid 0/1, deco 0-24)");
                    println!("  paint [x y]       apply brush at focus (or x,y) with radius");
                    println!("  radius <0-3>      brush radius");
                    println!("  node <wood|stone|iron|herb|slime|gem|-> [x y]  place/remove node");
                    println!("  portal <zone|-> [x y]          place/remove portal");
                    println!("  camp <x> <y>      move save camp (zone 0)");
                    println!("  show              render whole zone");
                    println!("  zone <0-16>       switch zone   (q / e: prev / next)");
                    println!("  save              persist this zone to sqlite");
                    println!("  reset             revert this zone to procedural");
                    println!("  diff              list tiles that differ from baseline");
                    println!("  quit              exit (unsaved edits are lost)");
                }
                "quit" | "q" if self.zone != 0 || t.len() < 2 => return 0,
                "quit" => return 0,
                "q" => {
                    self.zone = if self.zone > 0 { self.zone - 1 } else { ZONE_COUNT - 1 };
                    let m = &self.sim.zones[self.zone as usize];
                    self.fx = (self.fx).min(m.w - 1);
                    self.fy = (self.fy).min(m.h - 1);
                }
                "e" => {
                    self.zone = (self.zone + 1) % ZONE_COUNT;
                    let m = &self.sim.zones[self.zone as usize];
                    self.fx = (self.fx).min(m.w - 1);
                    self.fy = (self.fy).min(m.h - 1);
                }
                "goto" => {
                    if t.len() >= 3 {
                        self.fx = t[1].parse().unwrap_or(self.fx);
                        self.fy = t[2].parse().unwrap_or(self.fy);
                    }
                }
                "set" => {
                    if t.len() >= 3 {
                        if let Some(f) = parse_field(t[1]) {
                            self.field = f;
                            self.val = t[2].parse().unwrap_or(0);
                        }
                    }
                }
                "radius" => {
                    if t.len() >= 2 {
                        self.radius = t[1].parse().unwrap_or(0).min(3) as u32;
                    }
                }
                "paint" => {
                    let (x, y) = if t.len() >= 3 {
                        (t[1].parse().unwrap_or(self.fx), t[2].parse().unwrap_or(self.fy))
                    } else {
                        (self.fx, self.fy)
                    };
                    self.do_paint(x, y);
                }
                "node" => {
                    if t.len() >= 2 {
                        let ty = if t[1] == "-" {
                            None
                        } else {
                            NODE_NAMES.iter().position(|n| *n == t[1]).map(|i| i as u8)
                        };
                        let (x, y) = if t.len() >= 4 {
                            (t[2].parse().unwrap_or(self.fx), t[3].parse().unwrap_or(self.fy))
                        } else {
                            (self.fx, self.fy)
                        };
                        set_node(&mut self.sim, self.zone, x, y, ty);
                    }
                }
                "portal" => {
                    if t.len() >= 2 {
                        let target = if t[1] == "-" {
                            None
                        } else {
                            Some(t[1].parse().unwrap_or(u32::MAX))
                        };
                        let (x, y) = if t.len() >= 4 {
                            (t[2].parse().unwrap_or(self.fx), t[3].parse().unwrap_or(self.fy))
                        } else {
                            (self.fx, self.fy)
                        };
                        set_portal(&mut self.sim, self.zone, x, y, target);
                    }
                }
                "camp" => {
                    if t.len() >= 3 && self.zone == 0 {
                        if let Some(t2) = self.sim.zones[0].town.as_mut() {
                            t2.save_camp = (t[1].parse().unwrap_or(0), t[2].parse().unwrap_or(0));
                        }
                    } else if self.zone != 0 {
                        println!("save camp only exists on zone 0");
                    }
                }
                "show" => {
                    let m = &self.sim.zones[self.zone as usize];
                    render(&self.sim, self.zone, 0, 0, m.w, m.h, Some((self.fx, self.fy)));
                }
                "zone" => {
                    if t.len() >= 2 {
                        if let Some(z) = t[1].parse().ok().filter(|z| *z < ZONE_COUNT) {
                            self.zone = z;
                            let m = &self.sim.zones[self.zone as usize];
                            self.fx = m.w / 2;
                            self.fy = m.h / 2;
                        }
                    }
                }
                "diff" => {
                    let seed = self.o.seed.unwrap_or(world_seed(&self.o.world));
                    let diffs = tile_diffs(seed, self.zone, &self.sim.zones[self.zone as usize]);
                    println!("{} tile(s) differ from procedural baseline", diffs.len());
                    for (x, y, b, s, d) in diffs.iter().take(60) {
                        println!("  ({:>3},{:>3}) biome {} solid {} deco {}", x, y, b, s, d);
                    }
                }
                "save" => {
                    save_zone(&mut self.sim, self.zone);
                }
                "reset" => {
                    if let Err(e) = self.sim.reset_level_zone(self.zone) {
                        println!("reset failed: {}", e);
                    } else {
                        println!("zone {} reverted to procedural", self.zone);
                    }
                }
                _ => println!("unknown command (try 'help')"),
            }
        }
    }
}

fn cmd_edit(o: &Opts, args: &[String]) {
    let zone: u32 = args.get(0).and_then(|s| s.parse().ok()).unwrap_or(0);
    if zone >= ZONE_COUNT {
        die("bad zone (0..16)");
    }
    let mut ed = Edit::new(zone, o.clone());
    ed.run();
}

// ---------------------------------------------------------------------- main
fn main() {
    let (o, cmd) = parse_args();
    if cmd.is_empty() {
        print_usage();
        return;
    }
    let c = cmd[0].as_str();
    match c {
        "status" => cmd_status(&o),
        "list" => cmd_list(&o),
        "show" => cmd_show(&o, &cmd[1..]),
        "diff" => cmd_diff(&o, &cmd[1..]),
        "tile" => cmd_tile(&o, &cmd[1..]),
        "paint" => cmd_paint(&o, &cmd[1..]),
        "rect" => cmd_rect(&o, &cmd[1..]),
        "fill" => cmd_fill(&o, &cmd[1..]),
        "node" => cmd_node(&o, &cmd[1..]),
        "portal" => cmd_portal(&o, &cmd[1..]),
        "camp" => cmd_camp(&o, &cmd[1..]),
        "save" => cmd_save(&o, &cmd[1..]),
        "reset" => cmd_reset(&o, &cmd[1..]),
        "edit" => cmd_edit(&o, &cmd[1..]),
        "-h" | "--help" | "help" => print_usage(),
        _ => {
            eprintln!("unknown command: {}", c);
            print_usage();
            exit(1);
        }
    }
}
