//! WorldSim — the authoritative Aetheria simulation. Runs on the server at a
//! fixed 30Hz. Clients send intents (Action/ Input); the sim validates
//! everything and emits SimEvents for VFX/UI. Deterministic world per seed.

use std::collections::HashMap;
use lf_core::{Rng, dist, dist2, fnv1a, normalize, face_from_vec};
use lf_world::*;
use lf_rpg::*;
use crate::events::*;
use crate::sim_quest::{Quest, QuestSlot, quest_bank, QUEST_CAP};
use crate::sim_bot::BotBrain;
use crate::save::CharSave;

pub const SIM_HZ: u32 = 30;
pub const DT: f32 = 1.0 / SIM_HZ as f32;
pub const ZONE_COUNT: usize = 17; // 1 overworld + 4 dungeons x 4 floors
pub const MAX_PLAYERS: usize = 24;
pub const GROUND_TTL: f32 = 180.0;
pub const LOOT_ROLL_DUR: f32 = 15.0; // party loot-roll window length (seconds)
pub const MON_RESPAWN: f32 = 20.0;
pub const BOSS_RESPAWN: f32 = 300.0;
pub const PLAYER_R: f32 = 0.35;
/// run-toggle multiplier: on foot, the RUN toggle doubles walking speed.
/// While ridden the toggle switches the mount's gait (walk <-> gallop) —
/// RUN_MULT never stacks on the mount multiplier.
pub const RUN_MULT: f32 = 2.0;

// ---------------------------------------------------------------------------
// Entities
// ---------------------------------------------------------------------------
#[derive(Clone, Debug, Default)]
pub struct Buff {
    pub name: String,
    pub t: f32,
    pub atk: f32,  // percent (0.25 = +25%)
    pub def: f32,
    pub crit: f32,
    pub dodge: f32,
    pub poison_t: f32,
    pub poison_dps: f32,
}

#[derive(Clone, Copy, Default)]
pub struct Input {
    pub dx: i8,
    pub dy: i8,
}

/// one-shot player intents (validated by the sim before effect)
#[derive(Clone)]
pub enum Action {
    Attack(u32),            // target monster id (0 = auto nearest)
    Ability(u8),            // 0..2
    ItemUse(u8),            // inventory slot
    Interact(u32),          // entity id: NPC/node/portal/chest/ground (0 = auto nearest)
    Craft(u32),             // recipe index
    Build(u8, i32, i32),    // build kind, tile
    Enchant(u8),            // 0..19 inv slot, 20..22 equipment slot
    ShopBuy(u32),           // stock index
    ShopSell(u8),           // inventory slot
    Equip(u8),              // inventory slot
    MoveItem(u8, u8),       // reorder
    ChestStore(u8),         // inv slot -> chest
    ChestTake(u8),          // chest idx -> inv
    TradeReq(u32),
    TradeOffer(u8, u32, u32), // inv slot, count, gold
    TradeConfirm,
    TradeCancel,
    MerchantList(u8, u32, u32), // inv slot, count, price
    MerchantDelist(u32),
    AhList(u8, u32, u32),
    AhBid(u32, u32),
    AhBuy(u32, u32),
    AhCancel(u32),
    QuestAccept(String),
    QuestAbandon(String),
    PartyInvite(u32),
    PartyLeave,
    PartyReq(u32), // target player id: "let me into your party"
    PartyRes(u32, u8), // anchor answers a request: who, ok
    PartyInvRes(u32, u8), // invitee answers an invite: inviter, ok
    PartyKick(u32), // leader drops a member from the party: pid
    LootRoll(u32, u8), // roll id + rule (0 NEED 1 GREED 2 OFFSPEC 3 PASS)
    /// chat: (channel, private target, text). Channel = one of the lf_net
    /// CHAT_* constants; `target` only matters for CHAT_PRIVATE (the receiver's
    /// character name or account name — the server routes/stores the PM).
    Chat(u8, String, String),
    GmSpawn(u8, String, u8, u8, u16), // mode, name, cls(255 rand), style(255 rand), level(0 rand)
    GmKick(u32),
    GmTeleport(i32, i32),
    SaveReq,
    SetMount(u8),            // mount id: 0 = dismount, 1.. = MOUNTS table
    SetRun(u8),              // 0/1: run toggle (doubles walking speed; a ridden
                             //   mount switches gait walk <-> gallop)
    Loot,                    // collect nearby ground drops (LOOT button / L)
    LootBag(u32),            // take one treasure bag's whole pile (bag id)
    EditTile(u32, i32, i32, u8, u8, u8), // zone, x, y, biome, solid, deco
    EditNode(u32, i32, i32, u8),         // zone, x, y, ty (255 = remove)
    EditCamp(u32, i32, i32),             // zone (zone 0 only), x, y
    EditPortal(u32, i32, i32, u32),      // zone, x, y, target (u32::MAX = remove)
    SaveLevel(u32),                      // zone
    ResetLevel(u32),                     // zone
}

#[derive(Clone, Debug)]
pub struct TradeState {
    pub peer: u32,
    pub item_slot: i8,
    pub item_cnt: u32,
    pub gold: u32,
    pub ready: bool,
    pub t: f32,
}

#[derive(Clone)]
pub struct Player {
    pub id: u32,
    pub net_slot: u32, // server connection slot (0 = offline)
    pub name: String,
    pub cls: u32,
    pub zone: u32,
    pub x: f32,
    pub y: f32,
    pub facing: f32,
    pub hp: f32,
    pub maxhp: f32,
    pub mp: f32,
    pub maxmp: f32,
    pub level: u32,
    pub xp: u32,
    pub gold: u32,
    pub atk: f32,
    pub def: f32,
    pub crit: f32,
    pub dodge: f32,
    pub spd: f32,
    pub rge: f32,
    pub inv: Vec<Item>,
    pub eq: [Option<Item>; 3],
    pub chest: Vec<Item>,
    pub buffs: Vec<Buff>,
    pub target: u32,
    pub combo: u32,
    pub combo_t: f32,
    pub atk_cd: f32,
    pub ab_cd: [f32; 3],
    pub dead: bool,
    pub respawn_t: f32,
    pub respawn: (u32, f32, f32),
    pub quests: HashMap<String, QuestSlot>,
    pub bot: Option<BotBrain>,
    pub gm: bool,
    pub tier: u32, // premium account tier: 0 free, 1 gold, 2 platinum, 3 diamond
    pub party: u32,
    /// pending invites this player issued (anchor view: leader or solo inviter)
    pub invites: Vec<u32>,
    /// pending join requests aimed at this player (leader or solo anchor)
    pub reqs: Vec<u32>,
    pub trade: Option<TradeState>,
    pub anim: u8,
    pub anim_t: f32,
    pub inp: Input,
    pub actions: Vec<Action>,
    pub gather_t: f32,
    pub gather_node: u32,
    pub open_npc: u32,
    pub chat_cd: f32,
    // anti-cheat
    pub ac_viol: f32,
    pub ac_warn: u32,
    pub ac_frozen: f32,
    pub ac_atk: f32,
    pub ac_banned: bool,
    pub last_pos: (f32, f32),
    // mounts & movement modes (transient — not saved)
    pub mount: u8, // rideable mount id: 0 = on foot, 1.. = lf_rpg::MOUNTS
    pub running: bool, // run toggle: doubles walking speed on foot; a ridden
                       //   mount's gait switch (walk <-> gallop)
}

impl Player {
    pub fn new(id: u32, name: String, cls: u32, level: u32, x: f32, y: f32, gm: bool) -> Self {
        let st = player_stats(cls, level, &[None, None, None]);
        let mut p = Player {
            id,
            net_slot: 0,
            name,
            cls,
            zone: 0,
            x,
            y,
            facing: 0.0,
            hp: st.maxhp,
            maxhp: st.maxhp,
            mp: st.maxmp,
            maxmp: st.maxmp,
            level,
            xp: 0,
            gold: if level > 1 { 50 + level * 20 } else { 20 },
            atk: st.atk,
            def: st.def,
            crit: st.crit,
            dodge: st.dodge,
            spd: st.spd,
            rge: st.rge,
            inv: Vec::new(),
            eq: [None, None, None],
            chest: Vec::new(),
            buffs: Vec::new(),
            target: 0,
            combo: 0,
            combo_t: 0.0,
            atk_cd: 0.0,
            ab_cd: [0.0; 3],
            dead: false,
            respawn_t: 0.0,
            respawn: (0, x, y),
            quests: HashMap::new(),
            bot: None,
            gm,
            tier: 0,
            party: 0,
            invites: Vec::new(),
            reqs: Vec::new(),
            trade: None,
            anim: 0,
            anim_t: 0.0,
            inp: Input::default(),
            actions: Vec::new(),
            gather_t: 0.0,
            gather_node: 0,
            open_npc: 0,
            chat_cd: 0.0,
            ac_viol: 0.0,
            ac_warn: 0,
            ac_frozen: 0.0,
            ac_atk: 0.0,
            ac_banned: false,
            last_pos: (x, y),
            mount: 0,
            running: false,
        };
        // starter gear
        let starter = match cls {
            0 => "sword_wood",
            1 => "staff_wood",
            2 => "dagger_wood",
            _ => "bow_wood",
        };
        p.inv.push(item(starter));
        p.inv.push(item("potion_hp1"));
        p.inv.push(item("potion_hp1"));
        p
    }

    /// effective stats including buffs
    pub fn stats_eff(&self) -> (f32, f32, f32, f32) {
        let (mut a, mut d, mut c, mut dg) = (self.atk, self.def, self.crit, self.dodge);
        for b in &self.buffs {
            a *= 1.0 + b.atk;
            d *= 1.0 + b.def;
            c += b.crit;
            dg += b.dodge;
        }
        (a, d, c, dg)
    }
    pub fn is_bot(&self) -> bool { self.bot.is_some() }
    pub fn is_ranged(&self) -> bool { CLASSES[self.cls as usize].ranged_basic }

    /// effective movement speed. On foot: base spd x run multiplier. Ridden,
    /// the run toggle is the mount's gait switch — walking pace (walk_mult)
    /// vs running pace (speed_mult); RUN_MULT no longer stacks on the mount.
    pub fn move_speed(&self) -> f32 {
        if self.mount != 0 {
            if let Some(m) = mount_def(self.mount) {
                return self.spd * if self.running { m.speed_mult } else { m.walk_mult };
            }
        }
        let run = if self.running { RUN_MULT } else { 1.0 };
        self.spd * run
    }
}

#[derive(Clone)]
pub struct Monster {
    pub id: u32,
    pub key: String,
    pub zone: u32,
    pub x: f32,
    pub y: f32,
    pub hp: f32,
    pub maxhp: f32,
    pub atk: f32,
    pub def: f32,
    pub level: u32,
    pub tier: u32,
    pub size: f32,
    pub ranged: bool,
    pub special: SpecialKind,
    pub summon_key: String,
    pub boss: bool,
    pub humanoid: bool,
    pub target: u32,
    pub atk_cd: f32,
    pub special_cd: f32,
    pub summon_done: bool,
    pub enraged: bool,
    pub stunned: f32,
    pub slowed: f32,
    pub poison_t: f32,
    pub poison_dps: f32,
    pub idle_t: f32,
    pub respawn_t: f32,
    pub spawn_x: f32,
    pub spawn_y: f32,
    pub wander_x: f32,
    pub wander_y: f32,
    pub wander_t: f32,
}

pub struct GroundItem {
    pub x: f32,
    pub y: f32,
    pub item: Item,
    pub zone: u32,
    pub ttl: f32,
}

/// A looted treasure source: a kill pile (monster drops pooled into one bag)
/// or a world chest. Items sit in `items`; lootable while non-empty.
pub struct LootBag {
    pub id: u32,
    pub zone: u32,
    pub x: f32,
    pub y: f32,
    pub kind: u8, // 0 kill pile 1 chest
    pub ttl: f32,
    pub items: Vec<Item>,
}

/// An open party loot-roll window: one item from a party kill, rolled by the
/// party (NEED / GREED / OFFSPEC / PASS, d100). Resolves early when every
/// living member has rolled, or at the deadline; nobody rolling leaves the
/// item on the ground as a normal pile.
pub struct LootRoll {
    pub id: u32,
    pub party: u32,
    pub zone: u32,
    pub x: f32,
    pub y: f32,
    pub item: Item,
    pub deadline: f32,
    /// (pid, rule 0=NEED 1=GREED 2=OFFSPEC 3=PASS, d100 roll)
    pub rolls: Vec<(u32, u8, u32)>,
}

pub struct Proj {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub owner: u32,
    pub is_monster: bool,
    pub atk: f32,
    pub mult: f32,
    pub crit: f32,
    pub aoe: f32,
    pub kind: u8, // 0 arrow 1 fire 2 ice 3 bolt 4 slime
    pub life: f32,
    pub zone: u32,
}

#[derive(Clone)]
pub struct Building {
    pub zone: u32,
    pub x: i32,
    pub y: i32,
    pub kind: BuildKind,
    pub hp: f32,
    pub ttl: f32,
    pub owner: u32,
    pub solid: bool,
}

#[derive(Clone)]
pub struct Listing {
    pub id: u32,
    pub kind: u8, // 0 auction 1 merchant
    pub owner: u32,
    pub item: Item,
    pub price: u32,
    pub bid: u32,
    pub bidder: u32,
    pub t: f32,
}

pub struct Npc {
    pub id: u32,
    pub key: String,
    pub name: String,
    pub role: String,
    pub zone: u32,
    pub x: f32,
    pub y: f32,
}

pub struct ZoneNode {
    pub id: u32,
    pub zone: u32,
    pub ty: u8,
    pub x: i32,
    pub y: i32,
    pub uses: u32,
    pub respawn_t: f32,
}

pub struct WorldBoss {
    pub t: f32,
    pub active: bool,
    pub announced: bool,
}

// ---------------------------------------------------------------------------
// WorldSim
// ---------------------------------------------------------------------------
pub struct WorldSim {
    pub seed: u32,
    pub world_name: String,
    pub tick: u64,
    pub t: f32,
    pub rng: Rng,
    pub zones: Vec<Map>,
    pub nodes: Vec<ZoneNode>,
    pub players: Vec<Player>,
    pub monsters: Vec<Monster>,
    pub projs: Vec<Proj>,
    pub ground: Vec<GroundItem>,
    pub bags: Vec<LootBag>,
    /// open party loot-roll windows (NEED/GREED/OFFSPEC/PASS from party kills)
    pub loot_rolls: Vec<LootRoll>,
    /// bumped on every party change; the server broadcasts M_PARTY_STATE on change
    pub party_ver: u32,
    pub buildings: Vec<Building>,
    pub npcs: Vec<Npc>,
    pub auction: Vec<Listing>,
    pub merchant: Vec<Listing>,
    pub quests: Vec<Quest>,
    pub wb: WorldBoss,
    pub events: Vec<SimEvent>,
    pub next_id: u32,
    pub level: Option<crate::level::LevelStore>,
}

impl WorldSim {
    pub fn new(seed: u32, world_name: &str) -> Self {
        let mut zones = Vec::with_capacity(ZONE_COUNT);
        zones.push(gen_overworld(seed));
        for ent in 0..4u32 {
            for floor in 0..4u32 {
                zones.push(gen_dungeon(seed, ent, floor));
            }
        }
        let mut nodes = Vec::new();
        for (z, map) in zones.iter().enumerate() {
            for n in gen_nodes(seed, z as u32, map) {
                nodes.push(ZoneNode {
                    id: 5000 + (z as u32 * 1000) + n.id,
                    zone: z as u32,
                    ty: n.ty,
                    x: n.x,
                    y: n.y,
                    uses: 3 + (n.id % 3),
                    respawn_t: 0.0,
                });
            }
        }

        let mut sim = WorldSim {
            seed,
            world_name: world_name.to_string(),
            tick: 0,
            t: 0.0,
            rng: Rng::new(seed ^ 0x9EED),
            zones,
            nodes,
            players: Vec::new(),
            monsters: Vec::new(),
            projs: Vec::new(),
            ground: Vec::new(),
            bags: Vec::new(),
            loot_rolls: Vec::new(),
            party_ver: 0,
            buildings: Vec::new(),
            npcs: Vec::new(),
            auction: Vec::new(),
            merchant: Vec::new(),
            quests: quest_bank(seed),
            wb: WorldBoss { t: WORLD_BOSS_INTERVAL, active: false, announced: false },
            events: Vec::new(),
            next_id: 1000,
            level: None,
        };

        // town NPCs (zone 0)
        if let Some(town) = sim.zones[0].town.as_ref() {
            let t = *town;
            let place = |key: &str, name: &str, role: &str, x: i32, y: i32| Npc {
                id: 9000 + key.len() as u32 + fnv1a(key) % 900,
                key: key.to_string(),
                name: name.to_string(),
                role: role.to_string(),
                zone: 0,
                x: x as f32 + 0.5,
                y: y as f32 + 0.5,
            };
            sim.npcs.push(place("mira", "Elder Mira", "quest", t.cx - 5, t.cy + 2));
            sim.npcs.push(place("squire", "Squire Pim", "squire", t.cx + 6, t.cy + 2));
            sim.npcs.push(place("broker", "Broker Fen", "shop", t.cx - 8, t.cy - 13));
            sim.npcs.push(place("thane", "Thane the Enchanter", "enchant", t.cx + 14, t.cy - 14));
            sim.npcs.push(place("guard", "Captain Aldric", "heal", t.castle_gate.0 + 1, t.castle_gate.1 + 1));
            sim.npcs.push(place("power", "Vex the Power Broker", "power", t.cx + 9, t.cy + 4));
            sim.npcs.push(place("king", "King Aldric IV", "king", t.throne.0, t.throne.1 + 1));
        }

        // monsters per zone
        for z in 0..ZONE_COUNT {
            sim.populate_zone(z as u32);
        }
        // enemy NPCs — humanoid hostile packs scattered across the whole map
        sim.spawn_enemy_npcs();
        // lootable treasure chests (deterministic per world seed)
        sim.gen_chests();
        // level editor persistence (per-zone delta store)
        if lf_db::available().is_some() {
            match crate::level::LevelStore::open(&sim.world_name, "aetheria_levels.sqlite") {
                Ok(ls) => match ls.load_all(&mut sim) {
                    Ok(n) => {
                        if n > 0 {
                            eprintln!("[level] restored edits for {n} zone(s)");
                        }
                        sim.level = Some(ls);
                    }
                    Err(e) => eprintln!("[level] load failed: {e}"),
                },
                Err(e) => eprintln!("[level] level store unavailable: {e}"),
            }
        }
        sim
    }

    pub fn save_point(&self) -> (u32, f32, f32) {
        if let Some(town) = self.zones[0].town.as_ref() {
            let t = *town;
            (0, t.save_camp.0 as f32 + 0.5, t.save_camp.1 as f32 + 0.5)
        } else {
            (0, 160.0, 112.0)
        }
    }
    /// persist the in-memory zone to the level DB (GM level editor)
    pub fn save_level_zone(&mut self, zone: u32) -> Result<u32, String> {
        let ls = self.level.as_ref().ok_or_else(|| "level store unavailable (SQLite missing)".to_string())?;
        ls.save_zone(&self, zone)
    }

    /// revert a zone to its generated state (in memory + DB)
    pub fn reset_level_zone(&mut self, zone: u32) -> Result<(), String> {
        let ls = self.level.as_ref().ok_or_else(|| "level store unavailable (SQLite missing)".to_string())?;
        ls.reset_zone(zone)?;
        self.zones[zone as usize] = crate::level::pristine_zone(self.seed, zone);
        self.nodes.retain(|n| n.zone != zone);
        for n in lf_world::gen_nodes(self.seed, zone, &self.zones[zone as usize]) {
            self.nodes.push(ZoneNode {
                id: 5000 + zone * 1000 + n.id,
                zone,
                ty: n.ty,
                x: n.x,
                y: n.y,
                uses: 3 + (n.id % 3),
                respawn_t: 0.0,
            });
        }
        Ok(())
    }

    pub fn is_save_camp(&self, zone: u32, x: f32, y: f32) -> bool {
        if zone != 0 {
            return false;
        }
        if let Some(town) = self.zones[0].town.as_ref() {
            let t = *town;
            dist(x, y, t.save_camp.0 as f32 + 0.5, t.save_camp.1 as f32 + 0.5) < 1.8
        } else {
            false
        }
    }

    pub fn ev(&mut self, e: SimEvent) {
        self.events.push(e);
    }

    pub fn drain_events(&mut self) -> Vec<SimEvent> {
        std::mem::take(&mut self.events)
    }

    // ------------------------------------------------------------------
    // Lookups
    // ------------------------------------------------------------------
    pub fn player(&self, id: u32) -> Option<&Player> {
        self.players.iter().find(|p| p.id == id)
    }
    pub fn player_mut(&mut self, id: u32) -> Option<&mut Player> {
        self.players.iter_mut().find(|p| p.id == id)
    }
    /// two players are party-mates — the party field carries the anchor pid
    /// (0 = solo), so mates carry the same non-zero party id. Party-mates
    /// never damage each other: no friendly fire inside a party
    pub fn same_party(&self, a: u32, b: u32) -> bool {
        let pa = self.player(a).map(|p| p.party).unwrap_or(0);
        pa != 0 && pa == self.player(b).map(|p| p.party).unwrap_or(0)
    }
    pub fn monster(&self, id: u32) -> Option<&Monster> {
        self.monsters.iter().find(|m| m.id == id)
    }
    pub fn find_npc(&self, key: &str) -> Option<&Npc> {
        self.npcs.iter().find(|n| n.key == key)
    }
    pub fn npc_at(&self, zone: u32, x: f32, y: f32, r: f32) -> Option<u32> {
        self.npcs.iter().find(|n| n.zone == zone && dist(n.x, n.y, x, y) < r).map(|n| n.id)
    }
    pub fn node_at(&self, zone: u32, x: f32, y: f32, r: f32) -> Option<u32> {
        self.nodes.iter().find(|n| n.zone == zone && n.uses > 0 && dist(n.x as f32 + 0.5, n.y as f32 + 0.5, x, y) < r).map(|n| n.id)
    }
    pub fn building_at(&self, zone: u32, tx: i32, ty: i32) -> Option<usize> {
        self.buildings.iter().position(|b| b.zone == zone && b.x == tx && b.y == ty)
    }
    pub fn quest(&self, key: &str) -> Option<&Quest> {
        self.quests.iter().find(|q| q.key == key)
    }
    pub fn zone_center(&self, zone: u32) -> (f32, f32) {
        let m = &self.zones[zone as usize];
        if zone == 0 {
            if let Some(t) = m.town.as_ref() {
                return (t.cx as f32 + 0.5, t.cy as f32 + 0.5);
            }
        }
        (m.w as f32 / 2.0, m.h as f32 / 2.0)
    }

    /// random open tile in zone (not near town/arena)
    pub fn random_open_tile(&mut self, zone: u32, r: f32, cx: f32, cy: f32) -> Option<(f32, f32)> {
        let map = &self.zones[zone as usize];
        for _ in 0..40 {
            let tx = self.rng.range(2, (map.w - 2) as u32) as i32;
            let ty = self.rng.range(2, (map.h - 2) as u32) as i32;
            if map.solid_at(tx, ty) || map.deco_at(tx, ty) != D_NONE {
                continue;
            }
            if zone == 0 {
                if let Some(t) = map.town.as_ref() {
                    let t = *t;
                    if dist2(tx as f32, ty as f32, t.cx as f32, t.cy as f32) < 400.0 {
                        continue; // town ring
                    }
                    if dist2(tx as f32, ty as f32, t.arena_center.0 as f32, t.arena_center.1 as f32) < (t.arena_r as f32 + 6.0).powi(2) {
                        continue;
                    }
                }
            }
            if r > 0.0 && cx > 0.0 && cy > 0.0 {
                if dist2(tx as f32, ty as f32, cx, cy) > r * r {
                    continue;
                }
            }
            return Some((tx as f32 + 0.5, ty as f32 + 0.5));
        }
        None
    }

    /// Deterministic treasure chests — one per zone, placed on open ground away
    /// from town/arena, filled from a tier-scaled loot pool (materials,
    /// potions, rolled gear). Same seed -> same chests; they live until looted
    /// or TTL-expired. Kill piles (monster drops pooled into one LootBag) are
    /// the other source of treasure.
    fn gen_chests(&mut self) {
        const CHEST_TTL: f32 = 1800.0; // 30 min — chests outlive ground drops
        for z in 0..ZONE_COUNT {
            let zs = self.seed ^ (0xC4E5 ^ (z as u32).wrapping_mul(0x9E3779B1));
            let mut rng = Rng::new(zs);
            let tier: u32 = if z == 0 { 1 } else { (((z - 1) % 4) + 1) as u32 };
            let mut spot = None;
            for _ in 0..60 {
                let map = &self.zones[z];
                let tx = rng.range(2, (map.w - 2) as u32) as i32;
                let ty = rng.range(2, (map.h - 2) as u32) as i32;
                if map.solid_at(tx, ty) || map.deco_at(tx, ty) != D_NONE {
                    continue;
                }
                if z == 0 {
                    if let Some(t) = map.town.as_ref() {
                        let t = *t;
                        if dist2(tx as f32, ty as f32, t.cx as f32, t.cy as f32) < 400.0 {
                            continue; // town ring
                        }
                        if dist2(tx as f32, ty as f32, t.arena_center.0 as f32, t.arena_center.1 as f32) < (t.arena_r as f32 + 6.0).powi(2) {
                            continue;
                        }
                    }
                }
                spot = Some((tx, ty));
                break;
            }
            let Some((tx, ty)) = spot else { continue };
            let mut items = Vec::new();
            let n = 3 + rng.range(0, 2); // 3..=5 stacks
            for _ in 0..n {
                let roll = rng.f32();
                let it = if roll < 0.45 {
                    // materials, tier-scaled pool
                    let pool: [&str; 4] = match tier {
                        1 => ["wood", "stone", "cloth", "herb"],
                        2 => ["bone", "leather", "iron", "herb"],
                        3 => ["iron", "leather", "bone", "gem"],
                        _ => ["iron", "gem", "leather", "enchant_crystal"],
                    };
                    let k = pool[rng.range(0, (pool.len() - 1) as u32) as usize];
                    let mut mit = item(k);
                    mit.count = 1 + rng.range(0, 2);
                    mit
                } else if roll < 0.70 {
                    // potions
                    let k = if rng.f32() < 0.5 { "potion_hp1" } else { "potion_mp1" };
                    let mut pit = item(k);
                    pit.count = 1 + rng.range(0, 1);
                    pit
                } else {
                    // gear: rolled by chest tier
                    let keys: [&str; 5] = match tier {
                        1 => ["sword_wood", "dagger_wood", "bow_wood", "staff_wood", "vest_leather"],
                        2 => ["sword_iron", "dagger_steel", "bow_hunt", "staff_arcane", "mail_iron"],
                        3 => ["sword_runed", "dagger_shadow", "bow_wind", "staff_ember", "plate_runed"],
                        _ => ["sword_dragon", "sword_undying", "bow_wind", "staff_ember", "armor_dragon"],
                    };
                    let k = keys[rng.range(0, (keys.len() - 1) as u32) as usize];
                    let rar = roll_rarity(tier, &mut rng);
                    rolled_item(k, tier, rar, &mut rng)
                };
                items.push(it);
            }
            self.bags.push(LootBag {
                id: self.next_id,
                zone: z as u32,
                x: tx as f32 + 0.5,
                y: ty as f32 + 0.5,
                kind: 1,
                ttl: CHEST_TTL,
                items,
            });
            self.next_id += 1;
        }
    }

    // ------------------------------------------------------------------
    // Spawn
    // ------------------------------------------------------------------
    pub fn spawn_player(&mut self, name: String, cls: u32, level: u32, tier: u32, from: Option<&CharSave>) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let (rz, rx, ry) = self.save_point();
        let mut p = Player::new(id, name.clone(), cls.min(3), level.max(1).min(50), rx, ry, name.to_lowercase().starts_with("gm_"));
        p.tier = tier.min(3);
        if let Some(c) = from {
            p.level = c.level.max(1).min(50);
            p.xp = c.xp;
            p.gold = c.gold;
            p.respawn = (c.respawn[0] as u32, c.respawn[1], c.respawn[2]);
            p.inv = crate::save::saves_to_items(&c.inv);
            let slot = |i: usize| c.eq.get(i).and_then(|o| o.as_ref()).map(|s| crate::save::save_to_item(s.clone()));
            p.eq = [slot(0), slot(1), slot(2)];
            p.chest = crate::save::saves_to_items(&c.chest);
            for (k, s, c2) in &c.quests {
                p.quests.insert(k.clone(), QuestSlot { status: *s, count: *c2, done_t: 0.0 });
            }
            p.gm = c.gm || p.gm;
            p.tier = c.tier.min(3);
        }
        let st = player_stats(p.cls, p.level, &p.eq);
        p.maxhp = st.maxhp;
        p.maxmp = st.maxmp;
        p.hp = st.maxhp;
        p.mp = st.maxmp;
        p.atk = st.atk;
        p.def = st.def;
        p.crit = st.crit;
        p.dodge = st.dodge;
        p.spd = st.spd;
        p.rge = st.rge;
        let _ = (rz, rx, ry);
        self.players.push(p);
        self.ev(SimEvent::Join { id, name, zone: 0 });
        id
    }

    pub fn remove_player(&mut self, id: u32) {
        if let Some(pos) = self.players.iter().position(|p| p.id == id) {
            let name = self.players[pos].name.clone();
            self.ev(SimEvent::Leave { id });
            self.players.swap_remove(pos);
            let _ = name;
        }
        for m in &mut self.monsters {
            if m.target == id {
                m.target = 0;
            }
        }
        // the leaver may have been an anchor, or been named in someone's
        // reqs / invites — drop the stale lists and refresh the snapshot
        for q in &mut self.players {
            q.reqs.retain(|r| *r != id);
            q.invites.retain(|r| *r != id);
        }
        self.party_ver += 1;
    }

    pub fn add_action(&mut self, pid: u32, a: Action) {
        if let Some(p) = self.player_mut(pid) {
            p.actions.push(a);
        }
    }

    /// (re)compute player derived stats after gear/level change
    pub fn refresh_stats(&mut self, pid: u32) {
        if let Some(p) = self.player_mut(pid) {
            Self::refresh_stats_rec(p);
        }
    }

    /// record-based refresh_stats — the acting player may be temporarily out of
    /// self.players (with_player swap_remove during exec_action), so the
    /// pid-based player_mut lookup can miss it. Takes the record directly.
    fn refresh_stats_rec(p: &mut Player) {
        let st = player_stats(p.cls, p.level, &p.eq);
        let ratio = if st.maxhp > 0.0 { p.hp / p.maxhp } else { 1.0 };
        let mpr = if st.maxmp > 0.0 { p.mp / p.maxmp } else { 1.0 };
        p.maxhp = st.maxhp;
        p.maxmp = st.maxmp;
        p.hp = (st.maxhp * ratio).min(st.maxhp);
        p.mp = (st.maxmp * mpr).min(st.maxmp);
        p.atk = st.atk;
        p.def = st.def;
        p.crit = st.crit;
        p.dodge = st.dodge;
        p.spd = st.spd;
        p.rge = st.rge;
    }

    pub fn give_xp(&mut self, pid: u32, amount: u32) {
        {
            let Some(p) = self.player_mut(pid) else { return };
            let rate = tier_perks(p.tier).xp_rate;
            p.xp += ((amount as f32) * rate).round() as u32;
        }
        loop {
            let (xp, level) = match self.player(pid) {
                Some(p) => (p.xp, p.level),
                None => break,
            };
            if level >= 50 || xp < xp_to_next(level) {
                break;
            }
            let need = xp_to_next(level);
            let nl = level + 1;
            if let Some(p) = self.player_mut(pid) {
                p.xp = xp - need;
                p.level = nl;
            }
            self.refresh_stats(pid);
            if let Some(p) = self.player_mut(pid) {
                p.hp = p.maxhp;
                p.mp = p.maxmp;
            }
            self.ev(SimEvent::LevelUp { id: pid, level: nl });
        }
    }

    /// record-based give_xp — same as give_xp but mutates the Player record
    /// directly instead of looking it up by pid. kill_monster uses this when
    /// the killer was moved out of self.players by with_player (exec_action),
    /// so player_mut(pid) would miss the acting player.
    fn give_xp_rec(&mut self, p: &mut Player, amount: u32) {
        let rate = tier_perks(p.tier).xp_rate;
        p.xp += ((amount as f32) * rate).round() as u32;
        loop {
            if p.level >= 50 || p.xp < xp_to_next(p.level) {
                break;
            }
            let need = xp_to_next(p.level);
            let nl = p.level + 1;
            p.xp -= need;
            p.level = nl;
            Self::refresh_stats_rec(p);
            p.hp = p.maxhp;
            p.mp = p.maxmp;
            self.ev(SimEvent::LevelUp { id: p.id, level: nl });
        }
    }

    pub fn give_item(p: &mut Player, it: &Item) -> bool {
        let cap = tier_perks(p.tier).inv_size;
        if p.inv.len() >= cap && p.inv.iter().all(|s| s.key != it.key || s.count >= 99) {
            return false;
        }
        let mut c = it.clone();
        stack(&mut p.inv, &mut c);
        true
    }

    // ------------------------------------------------------------------
    // Monsters
    // ------------------------------------------------------------------
    pub fn spawn_monster(&mut self, zone: u32, key: &str, x: f32, y: f32, depth: f32) -> u32 {
        let md = match lf_rpg::monster(key) {
            Some(m) => m,
            None => return 0,
        };
        let id = self.next_id;
        self.next_id += 1;
        let (hp, atk, def) = if md.boss {
            (md.hp, md.atk, md.def)
        } else {
            monster_scaled(md, depth)
        };
        let level = (((md.tier - 1).max(1)) * 8 + 1 + (depth as u32) * 3).min(50);
        let m = Monster {
            id,
            key: md.key.to_string(),
            zone,
            x,
            y,
            hp,
            maxhp: hp,
            atk,
            def,
            level,
            tier: md.tier,
            size: md.size,
            ranged: md.ranged,
            special: md.special,
            summon_key: md.summon_key.to_string(),
            boss: md.boss,
            humanoid: md.humanoid,
            target: 0,
            atk_cd: 0.5,
            special_cd: 5.0,
            summon_done: false,
            enraged: false,
            stunned: 0.0,
            slowed: 0.0,
            poison_t: 0.0,
            poison_dps: 0.0,
            idle_t: 0.0,
            respawn_t: 0.0,
            spawn_x: x,
            spawn_y: y,
            wander_x: x,
            wander_y: y,
            wander_t: 0.0,
        };
        self.monsters.push(m);
        id
    }

    fn populate_zone(&mut self, zone: u32) {
        let depth = if zone == 0 { 0.0 } else { ((zone - 1) % 4) as f32 };
        let table = spawn_table(zone);
        for (key, min, max) in table {
            let span = (*max).max(*min) - *min;
            let n = *min + if span > 0 { self.rng.range(0, span) } else { 0 };
            for _ in 0..n {
                if let Some((x, y)) = self.random_open_tile(zone, 0.0, 0.0, 0.0) {
                    self.spawn_monster(zone, key, x, y, depth);
                }
            }
        }
        // dungeon boss on floor 3
        if zone >= 1 && (zone - 1) % 4 == 3 {
            let ent = ((zone - 1) / 4) as usize;
            let (cx, cy) = self.zone_center(zone);
            self.spawn_monster(zone, DUNGEON_BOSSES[ent % DUNGEON_BOSSES.len()], cx, cy, depth);
        }
    }

    /// Enemy NPCs — humanoid hostiles (red bar, name label, carried gear
    /// inventory) placed across the whole map: a pack per zone, scaled by
    /// dungeon depth. They fight like monsters (aggro, chase, melee/bolt),
    /// respawn at their spawn tile, and drop their whole inventory into a loot
    /// pile for whoever kills them.
    fn spawn_enemy_npcs(&mut self) {
        for z in 0..ZONE_COUNT {
            let z = z as u32;
            let depth = if z == 0 { 0.0 } else { ((z - 1) % 4) as f32 };
            let n = if z == 0 { self.rng.range(20, 33) } else { self.rng.range(7, 13) };
            for _ in 0..n {
                let key = self.enemy_npc_key(z, depth);
                if let Some((x, y)) = self.random_open_tile(z, 0.0, 0.0, 0.0) {
                    self.spawn_monster(z, key, x, y, depth);
                }
            }
        }
    }

    /// which enemy NPC walks a zone: overworld runs the tier 1-2 packs, shallow
    /// dungeon floors mix in soldiers, deep floors send knights and reapers
    fn enemy_npc_key(&mut self, zone: u32, depth: f32) -> &'static str {
        let roll = self.rng.range(0, 100);
        if zone == 0 {
            if roll < 40 {
                "foe_marauder"
            } else if roll < 70 {
                "foe_archer"
            } else {
                "foe_soldier"
            }
        } else if depth <= 1.0 {
            if roll < 50 {
                "foe_soldier"
            } else if roll < 70 {
                "foe_marauder"
            } else {
                "foe_archer"
            }
        } else {
            if roll < 45 {
                "foe_knight"
            } else if roll < 75 {
                "foe_reaper"
            } else {
                "foe_soldier"
            }
        }
    }

    /// nearest live monster in zone within radius; max_level 0 = any
    pub fn find_monster_near(&self, zone: u32, x: f32, y: f32, radius: f32, max_level: u32) -> u32 {
        let mut best = 0u32;
        let mut best_d = radius;
        for m in &self.monsters {
            if m.zone != zone || m.hp <= 0.0 {
                continue;
            }
            if max_level > 0 && m.level > max_level {
                continue;
            }
            let d = dist(m.x, m.y, x, y);
            if d <= best_d {
                best_d = d;
                best = m.id;
            }
        }
        best
    }

    // ------------------------------------------------------------------
    // Zone transitions
    // ------------------------------------------------------------------
    pub fn enter_zone(&mut self, pid: u32, target: u32) {
        if target as usize >= self.zones.len() {
            return;
        }
        let prev = self.player(pid).map(|p| p.zone).unwrap_or(0);
        if target == prev {
            return;
        }
        let (x, y) = if target == 0 {
            // leaving a dungeon for overworld: find overworld portal to prev zone
            let pos = self.zones[0].portals.iter().find(|p| p.target == prev);
            match pos {
                Some(p) => (p.x as f32 + 1.5, p.y as f32 + 0.5),
                None => {
                    let sp = self.save_point();
                    (sp.1, sp.2)
                }
            }
        } else {
            // entering a dungeon: find its portal pointing back to prev zone
            let map = &self.zones[target as usize];
            let pos = map.portals.iter().find(|p| p.target == prev);
            match pos {
                Some(p) => (p.x as f32 + 0.5, p.y as f32 + 1.5),
                None => self.zone_center(target),
            }
        };
        if let Some(p) = self.player_mut(pid) {
            p.zone = target;
            p.x = x;
            p.y = y;
            p.last_pos = (x, y);
            p.gather_node = 0;
            p.gather_t = 0.0;
            p.target = 0;
        }
        self.ev(SimEvent::Portal { id: pid, zone: target });
    }

    /// returns the zone id if a portal is under (x,y) in zone, else None
    pub fn portal_at(&self, zone: u32, x: f32, y: f32) -> Option<u32> {
        let map = &self.zones[zone as usize];
        map.portals.iter().find(|p| dist(p.x as f32 + 0.5, p.y as f32 + 0.5, x, y) < 1.0).map(|p| p.target)
    }

    // ------------------------------------------------------------------
    // Main step
    // ------------------------------------------------------------------
    pub fn step(&mut self) {
        self.tick += 1;
        self.t += DT;
        self.step_actions();
        self.step_movement();
        crate::sim_quest::tick_reach(self);
        self.step_projectiles();
        self.step_monsters();
        self.step_buffs_and_pickup();
        self.step_nodes();
        self.step_buildings();
        self.step_listings();
        self.step_loot_rolls();
        self.step_boss_cycle();
        self.step_respawns();
        crate::sim_bot::bot_tick(self);
        self.step_anticheat();
    }

    fn step_actions(&mut self) {
        for i in 0..self.players.len() {
            let actions = std::mem::take(&mut self.players[i].actions);
            for a in actions {
                self.exec_action(i, a);
            }
        }
    }

    /// run `f` with the player at index `i` temporarily moved out of
    /// `self.players` — the module helpers need a `&mut Player` that does not
    /// alias `self.players` (borrow checker), so they receive the local.
    fn with_player<R>(&mut self, i: usize, f: impl FnOnce(&mut Self, &mut Player) -> R) -> R {
        let mut p = self.players.swap_remove(i);
        let r = f(self, &mut p);
        // BUGFIX: swap_remove moved the previous LAST element into slot i.
        // The old code wrote `p` straight back into slot i, silently
        // overwriting (killing) that displaced player — with 2+ players the
        // victim vanished from the sim after the very first tick, so every
        // client that joined after the first one had no character in world.
        if i < self.players.len() {
            std::mem::swap(&mut self.players[i], &mut p); // p back to slot i; displaced into p
            self.players.push(p); // displaced player to the end (nothing lost)
        } else {
            self.players.push(p);
        }
        r
    }

    fn exec_action(&mut self, i: usize, a: Action) {
        if self.players[i].dead {
            return;
        }
        match a {
            Action::Attack(t) => self.with_player(i, |sim, p| sim.do_attack(p, t)),
            Action::Ability(s) => self.with_player(i, |sim, p| sim.do_ability(p, s)),
            Action::ItemUse(s) => self.with_player(i, |sim, p| sim.do_item_use(p, s)),
            Action::Interact(id) => self.with_player(i, |sim, p| sim.do_interact(p, id)),
            Action::Craft(i2) => self.with_player(i, |sim, p| crate::sim_economy::do_craft(sim, p, i2)),
            Action::Build(k, x, y) => self.with_player(i, |sim, p| crate::sim_economy::do_build(sim, p, k, x, y)),
            Action::Enchant(s) => self.with_player(i, |sim, p| crate::sim_economy::do_enchant(sim, p, s)),
            Action::ShopBuy(i2) => self.with_player(i, |sim, p| crate::sim_economy::do_shop_buy(sim, p, i2)),
            Action::ShopSell(s) => self.with_player(i, |sim, p| crate::sim_economy::do_shop_sell(sim, p, s)),
            Action::Equip(s) => self.with_player(i, |sim, p| crate::sim_economy::do_equip(sim, p, s)),
            Action::MoveItem(a2, b2) => self.with_player(i, |sim, p| crate::sim_economy::do_move_item(sim, p, a2, b2)),
            Action::ChestStore(s) => self.with_player(i, |sim, p| crate::sim_economy::do_chest_store(sim, p, s)),
            Action::ChestTake(s) => self.with_player(i, |sim, p| crate::sim_economy::do_chest_take(sim, p, s)),
            Action::TradeReq(pid) => self.with_player(i, |sim, p| crate::sim_economy::do_trade_req(sim, p, pid)),
            Action::TradeOffer(s, c, g) => self.with_player(i, |sim, p| crate::sim_economy::do_trade_offer(sim, p, s, c, g)),
            Action::TradeConfirm => self.with_player(i, |sim, p| crate::sim_economy::do_trade_confirm(sim, p)),
            Action::TradeCancel => self.with_player(i, |sim, p| crate::sim_economy::do_trade_cancel(sim, p)),
            Action::MerchantList(s, c, pr) => self.with_player(i, |sim, p| crate::sim_economy::do_merchant_list(sim, p, s, c, pr)),
            Action::MerchantDelist(l) => self.with_player(i, |sim, p| crate::sim_economy::do_merchant_delist(sim, p, l)),
            Action::AhList(s, c, pr) => self.with_player(i, |sim, p| crate::sim_economy::do_ah_list(sim, p, s, c, pr)),
            Action::AhBid(l, pr) => self.with_player(i, |sim, p| crate::sim_economy::do_ah_bid(sim, p, l, pr)),
            Action::AhBuy(l, pr) => self.with_player(i, |sim, p| crate::sim_economy::do_ah_buy(sim, p, l, pr)),
            Action::AhCancel(l) => self.with_player(i, |sim, p| crate::sim_economy::do_ah_cancel(sim, p, l)),
            Action::QuestAccept(k) => self.with_player(i, |sim, p| crate::sim_quest::do_accept(sim, p, &k)),
            Action::QuestAbandon(k) => self.with_player(i, |sim, p| crate::sim_quest::do_abandon(sim, p, &k)),
            Action::PartyInvite(pid) => self.do_party_invite(i, pid),
            Action::PartyLeave => self.do_party_leave(i),
            Action::PartyReq(target) => self.do_party_req(i, target),
            Action::PartyRes(who, ok) => self.do_party_res(i, who, ok),
            Action::PartyInvRes(inviter, ok) => self.do_party_inv_res(i, inviter, ok),
            Action::PartyKick(pid) => self.do_party_kick(i, pid),
            Action::LootRoll(id, rule) => self.do_loot_roll(i, id, rule),
            Action::Chat(chan, target, t) => self.do_chat(i, chan, target, t),
            Action::GmSpawn(mode, name, cls, style, level) => {
                let gm = self.players[i].gm;
                if gm {
                    self.with_player(i, |sim, p| crate::sim_bot::gm_spawn_bot(sim, p, mode, &name, cls, style, level));
                }
            }
            Action::GmKick(id) => {
                let gm = self.players[i].gm;
                if gm {
                    self.with_player(i, |sim, p| crate::sim_bot::gm_kick_bot(sim, p, id));
                }
            }
            Action::GmTeleport(x, y) => {
                let gm = self.players[i].gm;
                if gm {
                    let p = &mut self.players[i];
                    p.x = x as f32 + 0.5;
                    p.y = y as f32 + 0.5;
                    p.last_pos = (p.x, p.y);
                }
            }
            Action::SaveReq => {
                let (zone, x, y, pid) = {
                    let p = &self.players[i];
                    (p.zone, p.x, p.y, p.id)
                };
                if self.is_save_camp(zone, x, y) {
                    let p = &mut self.players[i];
                    p.respawn = (zone, x, y);
                    self.ev(SimEvent::SaveOk { id: pid });
                } else {
                    self.ev(SimEvent::System { text: "You must be at the save camp to save.".into() });
                }
            }
            Action::SetMount(id) => self.do_set_mount(i, id),
            Action::SetRun(v) => self.do_set_run(i, v),
            Action::Loot => self.with_player(i, |sim, p| sim.do_loot(p)),
            Action::LootBag(id) => self.with_player(i, |sim, p| sim.do_loot_bag(p, id)),
            Action::EditTile(zone, x, y, biome, solid, deco) => {
                let gm = self.players[i].gm;
                crate::level::edit_tile(self, gm, zone, x, y, biome, solid, deco);
            }
            Action::EditNode(zone, x, y, ty) => {
                let gm = self.players[i].gm;
                crate::level::edit_node(self, gm, zone, x, y, ty);
            }
            Action::EditCamp(zone, x, y) => {
                let gm = self.players[i].gm;
                crate::level::edit_camp(self, gm, zone, x, y);
            }
            Action::EditPortal(zone, x, y, target) => {
                let gm = self.players[i].gm;
                crate::level::edit_portal(self, gm, zone, x, y, target);
            }
            Action::SaveLevel(zone) => {
                let gm = self.players[i].gm;
                crate::level::edit_commit(self, gm, zone);
            }
            Action::ResetLevel(zone) => {
                let gm = self.players[i].gm;
                crate::level::edit_reset(self, gm, zone);
            }
        }
    }

    fn do_chat(&mut self, i: usize, chan: u8, target: String, t: String) {
        let (cd, pid) = {
            let p = &self.players[i];
            (p.chat_cd, p.id)
        };
        if cd > 0.0 {
            return;
        }
        let t: String = t.chars().take(90).collect::<String>().replace('\0', "");
        if t.trim().is_empty() {
            return;
        }
        let chan = chan.min(lf_net::CHAT_PRIVATE);
        // a private message needs a target; the server routes by char name or account
        if chan == lf_net::CHAT_PRIVATE && target.trim().is_empty() {
            self.ev(SimEvent::System { text: "Pick a private chat target.".into() });
            return;
        }
        self.players[i].chat_cd = 0.5;
        self.ev(SimEvent::Chat { from: pid, text: t, chan, target });
    }

    /// mount / dismount: `id` 0 = on foot, 1.. = lf_rpg::MOUNTS table
    fn do_set_mount(&mut self, i: usize, id: u8) {
        let (name, cur) = {
            let p = &self.players[i];
            (p.name.clone(), p.mount)
        };
        if id == cur {
            return;
        }
        if id != 0 && mount_def(id).is_none() {
            self.ev(SimEvent::System { text: "Unknown mount.".into() });
            return;
        }
        self.players[i].mount = id;
        // mounting breaks the run toggle — you can't ride at a run: the mount
        // starts at walking pace and the RUN toggle switches gaits while
        // ridden (dismounting keeps the flag: the foot run resumes)
        if id != 0 {
            self.players[i].running = false;
        }
        if let Some(md) = mount_def(id) {
            self.ev(SimEvent::System { text: format!("{} mounts a {}.", name, md.name.to_lowercase()) });
        } else {
            self.ev(SimEvent::System { text: format!("{} dismounts.", name) });
        }
    }

    /// run toggle: doubles walking speed on foot; while ridden it switches the
    /// mount's gait (walk <-> gallop) — RUN_MULT never stacks on the mount
    fn do_set_run(&mut self, i: usize, v: u8) {
        let (name, cur, mounted) = {
            let p = &self.players[i];
            (p.name.clone(), p.running, p.mount != 0)
        };
        let now = v != 0;
        if cur == now {
            return;
        }
        self.players[i].running = now;
        if now {
            let text = if mounted {
                format!("{} breaks into a gallop!", name)
            } else {
                format!("{} breaks into a run!", name)
            };
            self.ev(SimEvent::System { text });
        } else {
            let text = if mounted {
                format!("{} slows to a walk.", name)
            } else {
                format!("{} stops running.", name)
            };
            self.ev(SimEvent::System { text });
        }
    }

    /// M_PARTY_INVITE — the inviter offers the target a spot. The invite lands
    /// on the inviter's anchor's list (a solo inviter is its own anchor; party
    /// id == anchor pid keeps the wire simple); the invitee answers with
    /// M_PARTY_INV_RES. Distance doesn't matter — the map does: both players
    /// have to stand in the same zone.
    fn do_party_invite(&mut self, i: usize, pid: u32) {
        let a = self.players[i].id;
        let (an, bn) = match (self.player(a), self.player(pid)) {
            (Some(a), Some(b)) if a.zone == b.zone => (a.name.clone(), b.name.clone()),
            _ => {
                self.ev(SimEvent::System { text: "That player is not in your zone.".into() });
                return;
            }
        };
        // anchor: the leader of the inviter's party, or the inviter themself
        let anchor = if self.players[i].party != 0 { self.players[i].party } else { a };
        if self.players[i].party != anchor {
            self.players[i].party = anchor;
        }
        if self.player(pid).map(|b| b.party == anchor).unwrap_or(false) {
            self.ev(SimEvent::System { text: format!("{} is already in the party.", bn) });
            return;
        }
        if let Some(q) = self.player_mut(anchor) {
            if !q.invites.contains(&pid) {
                q.invites.push(pid);
            }
        }
        self.party_ver += 1;
        self.ev(SimEvent::System { text: format!("{} invited {} to a party.", an, bn) });
    }

    /// M_PARTY_LEAVE — drop the party, and clear the stale reqs/invites that
    /// named the leaver (they were aimed at an anchor that no longer leads it).
    fn do_party_leave(&mut self, i: usize) {
        let me = self.players[i].id;
        self.players[i].party = 0;
        for q in self.players.iter_mut() {
            q.reqs.retain(|r| *r != me);
            q.invites.retain(|r| *r != me);
        }
        self.party_ver += 1;
        self.ev(SimEvent::System { text: "You left the party.".into() });
    }

    /// M_PARTY_REQ — "let me into your party": the requester asks the target
    /// (the anchor of their party, or solo) to take them in. The request lands
    /// on the target's party leader's reqs list (the target themself when
    /// solo) — only the leader answers join requests, with M_PARTY_RES.
    fn do_party_req(&mut self, i: usize, target: u32) {
        let me = self.players[i].id;
        let (mn, tn) = match (self.player(me), self.player(target)) {
            (Some(a), Some(b)) if a.zone == b.zone => (a.name.clone(), b.name.clone()),
            _ => {
                self.ev(SimEvent::System { text: "That player is not in your zone.".into() });
                return;
            }
        };
        // the request rides the target's party leader (party id == anchor pid);
        // a solo target is its own anchor
        let tparty = self.player(target).map(|p| p.party).unwrap_or(0);
        let anchor = if tparty != 0 { tparty } else { target };
        if let Some(q) = self.player_mut(anchor) {
            if !q.reqs.contains(&me) {
                q.reqs.push(me);
            }
        }
        self.party_ver += 1;
        self.ev(SimEvent::System { text: format!("{} asked {} for an invite.", mn, tn) });
    }

    /// M_PARTY_RES — the anchor answers a join request (who, ok). The request
    /// drops off the list either way; an accept folds the requester into the
    /// anchor's party (solo anchor: their own pid).
    fn do_party_res(&mut self, i: usize, who: u32, ok: u8) {
        let me = self.players[i].id;
        // only the party leader answers: requests ride the leader's list, and a
        // member answering one would fold the requester into a party they don't
        // lead (party id == anchor pid: the leader's party is their own id)
        if self.players[i].party != 0 && self.players[i].party != me {
            self.ev(SimEvent::System { text: "Only the party leader can answer join requests.".into() });
            return;
        }
        if let Some(q) = self.player_mut(me) {
            q.reqs.retain(|r| *r != who);
        }
        let (mn, wn) = match (self.player(me), self.player(who)) {
            (Some(a), Some(b)) => (a.name.clone(), b.name.clone()),
            _ => return, // the requester is gone: the list drop above is enough
        };
        if ok != 0 {
            let anchor = if self.players[i].party != 0 { self.players[i].party } else { me };
            if self.players[i].party != anchor {
                self.players[i].party = anchor;
            }
            if let Some(q) = self.player_mut(who) {
                q.party = anchor;
            }
            self.party_ver += 1;
            self.ev(SimEvent::System { text: format!("{} joined {}'s party.", wn, mn) });
        } else {
            self.party_ver += 1;
            self.ev(SimEvent::System { text: format!("{} declined {}'s request.", mn, wn) });
        }
    }

    /// M_PARTY_INV_RES — the invitee answers an invite (inviter, ok). The
    /// answer clears the invite off the inviter's list either way; an accept
    /// folds the invitee into the inviter's party (solo inviter: their own pid).
    fn do_party_inv_res(&mut self, i: usize, inviter: u32, ok: u8) {
        let me = self.players[i].id;
        if let Some(q) = self.player_mut(inviter) {
            q.invites.retain(|r| *r != me);
        }
        let (mn, inn) = match (self.player(me), self.player(inviter)) {
            (Some(a), Some(b)) => (a.name.clone(), b.name.clone()),
            _ => return,
        };
        if ok != 0 {
            let iparty = self.player(inviter).map(|p| p.party).unwrap_or(0);
            let anchor = if iparty != 0 { iparty } else { inviter };
            if let Some(q) = self.player_mut(inviter) {
                q.party = anchor;
            }
            if let Some(q) = self.player_mut(me) {
                q.party = anchor;
            }
            self.party_ver += 1;
            self.ev(SimEvent::System { text: format!("{} joined {}'s party.", mn, inn) });
        } else {
            self.party_ver += 1;
            self.ev(SimEvent::System { text: format!("{} declined {}'s invite.", mn, inn) });
        }
    }

    /// M_PARTY_KICK — the leader drops one member from the party: the member
    /// goes solo, and stale reqs/invites naming them clear (as on leave). Only
    /// the leader kicks (party id == anchor pid: the leader's party is their
    /// own id), and the leader cannot kick themself — that is a leave.
    fn do_party_kick(&mut self, i: usize, pid: u32) {
        let me = self.players[i].id;
        if self.players[i].party == 0 || self.players[i].party != me {
            self.ev(SimEvent::System { text: "Only the party leader can kick.".into() });
            return;
        }
        let kn = match self.player_mut(pid) {
            Some(t) if pid != me && t.party == me => {
                t.party = 0;
                t.name.clone()
            }
            _ => {
                self.ev(SimEvent::System { text: "No such party member.".into() });
                return;
            }
        };
        for q in self.players.iter_mut() {
            q.reqs.retain(|r| *r != pid);
            q.invites.retain(|r| *r != pid);
        }
        self.party_ver += 1;
        self.ev(SimEvent::System { text: format!("{} was kicked from the party.", kn) });
    }

    /// M_LOOT_ROLL — a party member rolls on an open loot window (rule, d100).
    /// One roll per member (re-roll replaces); the window resolves early once
    /// every living member in the roll's zone has rolled, or at the deadline.
    fn do_loot_roll(&mut self, i: usize, roll_id: u32, rule: u8) {
        let me = self.players[i].id;
        let rule = rule.min(3);
        let ri = match self.loot_rolls.iter().position(|r| r.id == roll_id) {
            Some(ri) => ri,
            None => {
                self.ev(SimEvent::System { text: "No such loot roll.".into() });
                return;
            }
        };
        let (party, zone) = (self.loot_rolls[ri].party, self.loot_rolls[ri].zone);
        if party != self.players[i].party || zone != self.players[i].zone {
            self.ev(SimEvent::System { text: "Only the earning party may roll.".into() });
            return;
        }
        let d100 = 1 + self.rng.range(0, 100);
        let rolls = &mut self.loot_rolls[ri].rolls;
        match rolls.iter().position(|(r, _, _)| *r == me) {
            Some(pi) => rolls[pi] = (me, rule, d100),
            None => rolls.push((me, rule, d100)),
        }
        // early resolve: every living member of the party in the roll's zone
        let done = self
            .players
            .iter()
            .filter(|q| q.party == party && q.zone == zone && !q.dead)
            .all(|q| rolls.iter().any(|(r, _, _)| *r == q.id));
        if done {
            self.resolve_loot_roll(ri);
        }
    }

    /// Resolve one loot roll: NEED > GREED > OFFSPEC (PASS never wins), then
    /// the highest d100; ties go to the lower pid. The winner's inventory takes
    /// the item (full inventory: it stays on the ground); nobody rolling leaves
    /// it on the ground as a normal drop.
    fn resolve_loot_roll(&mut self, ri: usize) {
        let roll = self.loot_rolls.remove(ri);
        let mut scored: Vec<(u8, u32, u32)> = roll
            .rolls
            .iter()
            .filter(|(_, rule, _)| *rule != 3) // PASS claims nothing
            .map(|(pid, rule, d100)| (4u8 - (*rule).min(3), *d100, *pid))
            .collect();
        // best = highest priority, then highest d100, then lowest pid
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        if let Some((_, _, wpid)) = scored.first() {
            let wpid = *wpid;
            let mut got = false;
            if let Some(w) = self.player_mut(wpid) {
                got = WorldSim::give_item(w, &roll.item);
            }
            if got {
                let wname = self.player(wpid).map(|w| w.name.clone()).unwrap_or_default();
                crate::sim_quest::on_pickup(self, wpid, &roll.item.key);
                self.ev(SimEvent::LootDone { id: roll.id, winner: wpid, wname, name: roll.item.name.clone() });
            } else {
                // the winner's inventory was full: it stays on the ground
                self.ground.push(GroundItem { x: roll.x, y: roll.y, item: roll.item.clone(), zone: roll.zone, ttl: GROUND_TTL });
                self.ev(SimEvent::LootDone { id: roll.id, winner: 0, wname: String::new(), name: roll.item.name.clone() });
            }
        } else {
            // nobody rolled: the item stays on the ground as a normal drop
            self.ground.push(GroundItem { x: roll.x, y: roll.y, item: roll.item.clone(), zone: roll.zone, ttl: GROUND_TTL });
            self.ev(SimEvent::LootDone { id: roll.id, winner: 0, wname: String::new(), name: roll.item.name.clone() });
        }
    }

    fn step_loot_rolls(&mut self) {
        let mut ri = 0;
        while ri < self.loot_rolls.len() {
            if self.loot_rolls[ri].deadline <= self.t {
                self.resolve_loot_roll(ri);
            } else {
                ri += 1;
            }
        }
    }

    // ------------------------------------------------------------------
    // Movement
    // ------------------------------------------------------------------
    fn step_movement(&mut self) {
        let nplayers = self.players.len();
        for i in 0..nplayers {
            let (pid, pz, px, py, do_portal) = {
                let p = &mut self.players[i];
            if p.dead {
                continue;
            }
            p.atk_cd -= DT;
            for cd in p.ab_cd.iter_mut() {
                *cd = (*cd - DT).max(0.0);
            }
            p.combo_t -= DT;
            if p.combo_t <= 0.0 {
                p.combo = 0;
            }
            p.chat_cd -= DT;
            p.ac_atk -= DT * 2.0;
            if p.ac_atk < 0.0 {
                p.ac_atk = 0.0;
            }
            // buff decay
            for b in p.buffs.iter_mut() {
                b.t -= DT;
            }
            p.buffs.retain(|b| b.t > 0.0);
            // mp regen
            p.mp = (p.mp + p.maxmp * 0.012 * DT).min(p.maxmp);

            if p.open_npc != 0 || p.ac_frozen > 0.0 {
                p.anim = 0;
                continue;
            }
            let dx = p.inp.dx as f32;
            let dy = p.inp.dy as f32;
            if dx != 0.0 || dy != 0.0 {
                let (nx, ny) = normalize(dx, dy);
                let map = &self.zones[p.zone as usize];
                let (ox, oy) = (p.x, p.y);
                let spd = p.move_speed();
                let (mx, my) = move_entity(map, p.x, p.y, nx * spd * DT, ny * spd * DT, PLAYER_R);
                p.x = mx;
                p.y = my;
                p.facing = face_from_vec(mx - ox, my - oy);
                p.anim = 1;
                p.anim_t += DT;
                // cancel gathering if we left the node
                if p.gather_node != 0 {
                    let gid = p.gather_node;
                    let pz = p.zone;
                    let (gx, gy) = (p.x, p.y);
                    let still = self.nodes.iter().any(|n| n.id == gid && n.zone == pz && dist(n.x as f32 + 0.5, n.y as f32 + 0.5, gx, gy) < 2.0);
                    if !still {
                        p.gather_node = 0;
                        p.gather_t = 0.0;
                    }
                }
                    (p.id, p.zone, p.x, p.y, true)
                } else {
                    if p.anim == 1 {
                        p.anim = 0;
                    }
                    (0, 0, 0.0, 0.0, false)
                }
            };
            if do_portal {
                if let Some(target) = self.portal_at(pz, px, py) {
                    if target != pz {
                        self.enter_zone(pid, target);
                        return; // player may have moved; next frame continues
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Player combat
    // ------------------------------------------------------------------
    fn do_attack(&mut self, p: &mut Player, target: u32) {
        let (dead, atk_cd, zone, x, y) = (p.dead, p.atk_cd, p.zone, p.x, p.y);
        if atk_cd > 0.0 || dead {
            return;
        }
        // pick target
        let mut tid = target;
        if tid == 0 {
            tid = self.find_monster_near(zone, x, y, 3.0, 0);
        }
        if tid == 0 {
            return;
        }
        // target resolution: a monster, or a player — AI players (and anyone
        // else standing there) can be swung at and shot; the bot answers back.
        // A party-mate is off-limits: no friendly fire inside a party — the
        // swing/shot passes through and the cooldown is not burned
        let (mx, my, mrge) = match self.monster(tid) {
            Some(m) => (m.x, m.y, m.size),
            None => match self.player(tid) {
                Some(tp) if tp.zone == zone && !tp.dead && tp.id != p.id && !self.same_party(p.id, tid) => (tp.x, tp.y, 0.5),
                _ => return,
            },
        };
        let d = dist(x, y, mx, my);
        let (pid, cls, rge, combo, combo_t) = (p.id, p.cls, p.rge, p.combo, p.combo_t);
        let ranged = p.is_ranged();
        let new_combo = if combo_t > 0.0 && !ranged { (combo + 1).min(2) } else { 0 };
        let cdef = &COMBOS[new_combo as usize];
        let (atk, _def, crit, _dodge) = p.stats_eff();
        p.facing = face_from_vec(mx - x, my - y);
        p.atk_cd = if ranged { 0.55 } else { 0.45 };
        p.ac_atk += 1.0;
        p.anim = 2;
        p.anim_t = 0.0;
        p.combo = new_combo;
        p.combo_t = COMBO_WINDOW;
        if ranged {
            let (nx, ny) = normalize(mx - x, my - y);
            self.projs.push(Proj {
                x,
                y,
                vx: nx * 11.0,
                vy: ny * 11.0,
                owner: pid,
                is_monster: false,
                atk,
                mult: cdef.mult,
                crit,
                aoe: 0.0,
                kind: if cls == 1 { 1 } else { 0 },
                life: 0.85,
                zone,
            });
        } else {
            if d > rge + 0.6 + mrge * 0.4 {
                return; // out of range — swing whiffs
            }
            if self.monster(tid).is_some() {
                self.hit_monster(p, tid, cdef.mult, cdef.knock, cdef.stun, 0, 1);
            } else {
                self.hit_player(p, tid, cdef.mult);
            }
        }
    }

    fn do_ability(&mut self, p: &mut Player, slot: u8) {
        let slot = slot as usize;
        if slot >= 3 || p.ab_cd[slot] > 0.0 || p.dead {
            return;
        }
        let def = abilities(p.cls)[slot];
        if p.mp < def.mp {
            return;
        }
        p.mp -= def.mp;
        p.ab_cd[slot] = def.cd;
        p.anim = 3;
        p.anim_t = 0.0;
        self.ev(SimEvent::Ability { id: p.id, slot: slot as u8 });
        let (atk, _d, crit, _dg) = p.stats_eff();
        let e = def.extra;
        match def.ty {
            AbTy::MeleeArc => {
                for m in self.monsters.clone() {
                    if m.zone != p.zone || m.hp <= 0.0 {
                        continue;
                    }
                    if dist(m.x, m.y, p.x, p.y) <= def.range + m.size * 0.4 {
                        self.hit_monster(p, m.id, def.mult, e.knock, e.stun, 0, 2);
                    }
                }
            }
            AbTy::Proj => {
                let tid = self.find_monster_near(p.zone, p.x, p.y, def.range, 0);
                let (dx, dy) = if tid != 0 {
                    let m = self.monster(tid).unwrap();
                    normalize(m.x - p.x, m.y - p.y)
                } else {
                    let a = p.facing;
                    ((a).cos(), (a).sin())
                };
                self.projs.push(Proj {
                    x: p.x,
                    y: p.y,
                    vx: dx * e.proj_speed.max(10.0),
                    vy: dy * e.proj_speed.max(10.0),
                    owner: p.id,
                    is_monster: false,
                    atk,
                    mult: def.mult,
                    crit,
                    aoe: e.proj_aoe,
                    kind: if p.cls == 1 { 1 } else { 0 },
                    life: def.range / e.proj_speed.max(10.0) + 0.1,
                    zone: p.zone,
                });
            }
            AbTy::Aoe => {
                for m in self.monsters.clone() {
                    if m.zone != p.zone || m.hp <= 0.0 {
                        continue;
                    }
                    if dist(m.x, m.y, p.x, p.y) <= e.aoe_r {
                        self.hit_monster(p, m.id, def.mult, 0.0, 0.0, 0, 3);
                        if e.slow_t > 0.0 {
                            if let Some(mm) = self.monster_mut(m.id) {
                                mm.slowed = e.slow_t;
                            }
                        }
                    }
                }
            }
            AbTy::AoePoint => {
                let (tx, ty) = {
                    let a = p.facing;
                    (p.x + a.cos() * def.range * 0.6, p.y + a.sin() * def.range * 0.6)
                };
                for m in self.monsters.clone() {
                    if m.zone != p.zone || m.hp <= 0.0 {
                        continue;
                    }
                    if dist(m.x, m.y, tx, ty) <= e.aoe_r {
                        self.hit_monster(p, m.id, def.mult, 0.5, 0.0, 0, 4);
                    }
                }
            }
            AbTy::Buff => {
                p.buffs.push(Buff {
                    name: def.name.to_string(),
                    t: e.buff_dur,
                    atk: e.buff_atk,
                    def: e.buff_def,
                    crit: e.buff_crit,
                    dodge: e.buff_dodge,
                    poison_t: e.poison_t,
                    poison_dps: e.poison_dps,
                });
                self.ev(SimEvent::Buff { id: p.id, name: def.name.into(), dur: e.buff_dur });
            }
            AbTy::Heal => {
                let h = p.maxhp * e.heal_pct;
                p.hp = (p.hp + h).min(p.maxhp);
                self.ev(SimEvent::Heal { id: p.id, amount: h as u32 });
            }
            AbTy::Blink => {
                let a = p.facing;
                let map = &self.zones[p.zone as usize];
                let mut nx = p.x + a.cos() * e.dash;
                let mut ny = p.y + a.sin() * e.dash;
                if map.solid_at(nx as i32, ny as i32) {
                    let (wx, wy) = map.nearest_walkable(nx as i32, ny as i32);
                    (nx, ny) = (wx as f32, wy as f32);
                }
                p.x = nx;
                p.y = ny;
                p.last_pos = (nx, ny);
                if e.buff_dodge > 0.0 {
                    p.buffs.push(Buff { name: def.name.to_string(), t: e.buff_dur, atk: 0.0, def: 0.0, crit: 0.0, dodge: e.buff_dodge, poison_t: 0.0, poison_dps: 0.0 });
                }
            }
        }
    }

    /// apply a hit from player to monster
    fn hit_monster(&mut self, p: &mut Player, mid: u32, mult: f32, knock: f32, stun: f32, kind: u8, _src: u8) {
        let (mdef, msize) = match self.monster(mid) {
            Some(m) => (m.def, m.size),
            None => return,
        };
        let (atk, _d, crit, _dg) = p.stats_eff();
        let mdodge = ((2.0 - msize) * 3.0).max(0.0).min(8.0);
        let res = calc_damage(atk, mdef, mult, crit, mdodge, &mut self.rng);
        if res.dodged {
            return;
        }
        let poison = p.buffs.iter().find(|b| b.poison_dps > 0.0).map(|pb| (pb.poison_t, pb.poison_dps));
        {
            let Some(mm) = self.monsters.iter_mut().find(|m| m.id == mid) else { return };
            mm.hp -= res.dmg;
            // aggro on hit: the monster starts fighting its attacker back —
            // the last hitter becomes the target (the aggro loop re-picks when
            // it drops: death, zone change, leash)
            mm.target = p.id;
            if stun > 0.0 {
                mm.stunned = stun.max(mm.stunned);
            }
            if let Some((pt, pd)) = poison {
                mm.poison_t = pt;
                mm.poison_dps = pd;
            }
            if knock > 0.0 {
                let (nx, ny) = normalize(mm.x - p.x, mm.y - p.y);
                let map = &self.zones[mm.zone as usize];
                let (mx2, my2) = move_entity(map, mm.x, mm.y, nx * knock * 0.6, ny * knock * 0.6, mm.size * 0.4);
                mm.x = mx2;
                mm.y = my2;
            }
        }
        self.ev(SimEvent::Damage { src: p.id, dst: mid, amount: res.dmg as u32, crit: res.crit, kind });
        if self.monster(mid).map(|m| m.hp <= 0.0).unwrap_or(false) {
            self.kill_monster(p, mid);
        }
    }

    /// apply a melee hit from player to player — the swing at an AI player (or
    /// anyone else targeted): damage, the bot's retaliation note, death check
    fn hit_player(&mut self, p: &mut Player, tid: u32, mult: f32) {
        let (tdef, tdodge) = match self.player(tid) {
            Some(tp) => (tp.def, tp.dodge),
            None => return,
        };
        let (atk, _d, crit, _dg) = p.stats_eff();
        let res = calc_damage(atk, tdef, mult, crit, tdodge, &mut self.rng);
        if res.dodged {
            return;
        }
        if let Some(tp) = self.player_mut(tid) {
            tp.hp -= res.dmg;
        }
        self.ev(SimEvent::Damage { src: p.id, dst: tid, amount: res.dmg as u32, crit: res.crit, kind: 0 });
        // the bot fights its attacker back
        self.note_player_hit(tid, p.id, 0);
        if self.player(tid).map(|t| t.hp <= 0.0).unwrap_or(false) {
            self.kill_player(tid, p.id);
        }
    }

    /// a hit landed on a player: bots fight back. A player attacker becomes
    /// the bot's fight-foe (it answers the swing); a monster attacker becomes
    /// its hunt target when it has none (it answers the bite). The fight-foe
    /// rides p.target so the client paints the red "hostile" bar.
    fn note_player_hit(&mut self, dst: u32, src_pid: u32, src_mon: u32) {
        let Some(p) = self.player_mut(dst) else { return };
        if p.bot.is_none() {
            return;
        }
        if src_pid != 0 {
            p.bot.as_mut().unwrap().foe_pid = src_pid;
        } else if src_mon != 0 {
            let br = p.bot.as_mut().unwrap();
            if br.target == 0 {
                br.target = src_mon;
            }
        }
        // a bot mid-gather drops everything when struck
        p.gather_node = 0;
        p.gather_t = 0.0;
    }

    pub fn monster_mut(&mut self, id: u32) -> Option<&mut Monster> {
        self.monsters.iter_mut().find(|m| m.id == id)
    }

    fn kill_monster(&mut self, p: &mut Player, mid: u32) {
        let killer = p.id;
        let m = match self.monster(mid) {
            Some(m) => m.clone(),
            None => return,
        };
        let md = match lf_rpg::monster(&m.key) {
            Some(d) => d,
            None => return,
        };
        self.ev(SimEvent::Kill { mon: mid, key: m.key.clone(), killer, gold: 0, xp: 0 });
        if m.boss {
            let name = md.name.to_string();
            self.ev(SimEvent::Boss { phase: 3, x: m.x, y: m.y, name });
        }
        // mark dead
        if let Some(mm) = self.monster_mut(mid) {
            mm.hp = 0.0;
            mm.respawn_t = if m.boss { BOSS_RESPAWN } else { MON_RESPAWN };
            mm.target = 0;
        }
        let (klevel, kparty, ktier) = (p.level, p.party, p.tier);
        // xp (with party share)
        let depth = if m.zone == 0 { 0.0 } else { ((m.zone - 1) % 4) as f32 };
        let base_xp = xp_for_kill(md, depth) + (m.level.saturating_sub(klevel)) * 2;
        // the killer's record may be temporarily out of self.players (with_player
        // swap_remove during exec_action). If it's still in players, use the
        // pid-based give_xp; otherwise p IS the real record — mutate it directly.
        let in_players = self.players.iter().any(|x| x.id == p.id);
        if in_players {
            self.give_xp(p.id, base_xp);
        } else {
            self.give_xp_rec(p, base_xp);
        }
        if kparty != 0 {
            let mates: Vec<u32> = self.players.iter()
                .filter(|q| q.id != killer && q.party == kparty && q.zone == m.zone && !q.dead && dist(q.x, q.y, m.x, m.y) < 15.0)
                .map(|q| q.id)
                .collect();
            for qid in mates {
                self.give_xp(qid, base_xp / 2);
            }
        }
        // gold (tier gold rate)
        let gold = ((md.gold.0 + self.rng.range(0, (md.gold.1 - md.gold.0).max(1)) as u32) as f32 * (1.0 + depth * 0.3)) * tier_perks(ktier).gold_rate;
        if in_players {
            if let Some(kp2) = self.player_mut(p.id) {
                kp2.gold += gold.round() as u32;
            }
        } else {
            p.gold += gold.round() as u32;
        }
        // drops: rolled once, then pooled into a single kill-pile LootBag
        // instead of one ground item per drop. No bag is created when every
        // drop failed its chance roll.
        let mut pile: Vec<Item> = Vec::new();
        for d in md.drops {
            if self.rng.f32() < d.chance {
                let cnt = d.cnt.0 + self.rng.range(0, (d.cnt.1 - d.cnt.0).max(1)) as u32;
                let it = if item_def(d.key).slot.is_some() || item_def(d.key).kind == ItemKind::Weapon || item_def(d.key).kind == ItemKind::Armor || item_def(d.key).kind == ItemKind::Trinket {
                    let rar = roll_rarity(md.tier, &mut self.rng);
                    rolled_item(d.key, md.tier, rar, &mut self.rng)
                } else {
                    let mut it = item(d.key);
                    it.count = cnt;
                    it
                };
                pile.push(it);
            }
        }
        if !pile.is_empty() {
            let jx = m.x + (self.rng.f32() - 0.5) * 1.5;
            let jy = m.y + (self.rng.f32() - 0.5) * 1.5;
            if kparty != 0 {
                // party kill: the pile becomes loot-roll windows instead of a
                // bag — one window per item, every living member may roll
                for it in pile {
                    let rid = self.next_id;
                    self.next_id += 1;
                    self.loot_rolls.push(LootRoll {
                        id: rid, party: kparty, zone: m.zone, x: jx, y: jy,
                        item: it.clone(), deadline: self.t + LOOT_ROLL_DUR, rolls: Vec::new(),
                    });
                    self.ev(SimEvent::LootOpen { id: rid, party: kparty, name: it.name.clone(), slot: it.slot.map(|s| s as u8).unwrap_or(0), rarity: it.rarity, x: jx, y: jy });
                }
            } else {
                // one floating name per pile: the best-rarity item in it
                let mut lname = String::new();
                let mut lrar = 0u32;
                let mut lcnt = 0u32;
                for it in &pile {
                    if it.rarity >= lrar {
                        lrar = it.rarity;
                        lname = it.name.clone();
                        lcnt = it.count;
                    }
                }
                let bid = self.next_id;
                self.next_id += 1;
                self.bags.push(LootBag { id: bid, zone: m.zone, x: jx, y: jy, kind: 0, ttl: GROUND_TTL, items: pile });
                self.ev(SimEvent::Loot { x: jx, y: jy, name: lname, rarity: lrar, count: lcnt });
                self.ev(SimEvent::BagDrop { id: bid, killer, x: jx, y: jy });
            }
        }
        // quest progress
        crate::sim_quest::on_kill(self, killer, &m.key);
    }

    // ------------------------------------------------------------------
    // Items
    // ------------------------------------------------------------------
    fn do_item_use(&mut self, p: &mut Player, slot: u8) {
        let slot = slot as usize;
        let it = match p.inv.get(slot) {
            Some(it) if it.kind == ItemKind::Potion => it,
            _ => return,
        };
        let (heal, mana) = (it.heal, it.mana);
        let name = it.name.clone();
        p.hp = (p.hp + heal * p.maxhp).min(p.maxhp);
        p.mp = (p.mp + mana * p.maxmp).min(p.maxmp);
        p.inv[slot].count -= 1;
        if p.inv[slot].count == 0 {
            p.inv.swap_remove(slot);
        }
        self.ev(SimEvent::ItemUse { id: p.id, name });
        self.ev(SimEvent::Heal { id: p.id, amount: (heal * p.maxhp) as u32 });
    }

    fn do_interact(&mut self, p: &mut Player, id: u32) {
        // id 0 = auto: nearest npc, then node, then portal
        let mut id2 = id;
        if id2 == 0 {
            id2 = self.npc_at(p.zone, p.x, p.y, 2.2).unwrap_or_else(|| {
                self.node_at(p.zone, p.x, p.y, 2.0).unwrap_or(0)
            });
            if id2 == 0 {
                // nearest interactable: npc or node within 2.5
                if let Some(n) = self.npc_at(p.zone, p.x, p.y, 2.5) {
                    id2 = n;
                } else if let Some(n) = self.node_at(p.zone, p.x, p.y, 2.2) {
                    id2 = n;
                }
            }
        }
        if id2 == 0 {
            return;
        }
        // NPC?
        if let Some(n) = self.npcs.iter().find(|n| n.id == id2) {
            if dist(n.x, n.y, p.x, p.y) > 2.5 {
                return;
            }
            let (nid, nkey) = (n.id, n.key.clone());
            p.open_npc = nid;
            crate::sim_quest::on_talk(self, p, &nkey);
            return;
        }
        // node?
        if let Some(n) = self.nodes.iter().find(|n| n.id == id2) {
            if n.zone != p.zone || n.uses == 0 {
                return;
            }
            if dist(n.x as f32 + 0.5, n.y as f32 + 0.5, p.x, p.y) > 1.8 {
                return;
            }
            p.gather_node = n.id;
            p.gather_t = 0.0;
            p.anim = 5;
            return;
        }
        // building (chest)?
        if let Some(bi) = self.buildings.iter().position(|b| b.zone == p.zone && dist(b.x as f32 + 0.5, b.y as f32 + 0.5, p.x, p.y) < 1.8) {
            let kind = self.buildings[bi].kind;
            let owner = self.buildings[bi].owner;
            let _ = (kind, owner);
            return; // chest UI handled client-side via actions
        }
    }

    /// LOOT (button / L hotkey): sweep the ground drops and treasure bags
    /// around the player into the inventory — dead-monster piles, dropped items
    /// and chests, nearest first. The walk-over pickup only covers the tiny tier
    /// radius; this reaches LOOT_R. A bag yields its whole pile (every item that
    /// fits); ground drops are taken one by one.
    fn do_loot(&mut self, p: &mut Player) {
        const LOOT_R: f32 = 2.5;
        let mut cands: Vec<(f32, usize, usize)> = self
            .ground
            .iter()
            .enumerate()
            .filter(|(_, g)| g.zone == p.zone)
            .map(|(gi, g)| (dist(g.x, g.y, p.x, p.y), gi, 0usize))
            .chain(
                self.bags
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.zone == p.zone)
                    .map(|(bi, b)| (dist(b.x, b.y, p.x, p.y), bi, 1usize)),
            )
            .filter(|(d, _, _)| *d <= LOOT_R)
            .collect();
        if cands.is_empty() {
            self.ev(SimEvent::System { text: "Nothing to loot nearby.".into() });
            return;
        }
        cands.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut taken_g: Vec<usize> = Vec::new();
        let mut blocked = false;
        let mut emptied: Vec<u32> = Vec::new();
        for (_, idx, kind) in cands {
            if kind == 0 {
                // give_item enforces the inventory cap (stacking slots accept
                // overflow); a refusal means the drop stays where it is
                let g = &self.ground[idx];
                if WorldSim::give_item(p, &g.item) {
                    let (gname, gcount, grarity, gkey) = (g.item.name.clone(), g.item.count, g.item.rarity, g.item.key.clone());
                    taken_g.push(idx);
                    self.ev(SimEvent::Pickup { id: p.id, name: gname, count: gcount, rarity: grarity });
                    crate::sim_quest::on_pickup(self, p.id, &gkey);
                } else {
                    blocked = true;
                }
            } else {
                // treasure bag: take the whole pile, item by item, until the
                // inventory refuses one — the rest stays in the bag
                let mut left: Vec<Item> = Vec::new();
                let n = self.bags[idx].items.len();
                for i in 0..n {
                    let it = self.bags[idx].items[i].clone();
                    if WorldSim::give_item(p, &it) {
                        let (bname, bcount, brarity, bkey) = (it.name.clone(), it.count, it.rarity, it.key.clone());
                        self.ev(SimEvent::Pickup { id: p.id, name: bname, count: bcount, rarity: brarity });
                        crate::sim_quest::on_pickup(self, p.id, &bkey);
                    } else {
                        left.push(it);
                        blocked = true;
                    }
                }
                self.bags[idx].items = left;
                if self.bags[idx].items.is_empty() {
                    emptied.push(self.bags[idx].id);
                }
            }
        }
        if blocked {
            self.ev(SimEvent::System { text: "Inventory full — drops stay on the ground.".into() });
        }
        // remove the taken ground drops; emptied treasure bags go, bags with
        // leftovers stay (the pile shrank)
        taken_g.sort_unstable();
        for gi in taken_g.into_iter().rev() {
            self.ground.remove(gi);
        }
        self.bags.retain(|b| !emptied.contains(&b.id));
    }

    /// M_LOOT_BAG (loot panel TAKE): take one treasure bag's whole pile.
    /// Range-checked against the bag position; a full inventory leaves the
    /// refused items in the bag.
    fn do_loot_bag(&mut self, p: &mut Player, bag_id: u32) {
        const LOOT_R: f32 = 2.5;
        let bi = match self.bags.iter().position(|b| b.id == bag_id) {
            Some(bi) => bi,
            None => {
                self.ev(SimEvent::System { text: "No such treasure.".into() });
                return;
            }
        };
        if self.bags[bi].zone != p.zone || dist(self.bags[bi].x, self.bags[bi].y, p.x, p.y) > LOOT_R {
            self.ev(SimEvent::System { text: "Too far away — walk closer to the treasure.".into() });
            return;
        }
        let mut blocked = false;
        let mut left: Vec<Item> = Vec::new();
        let n = self.bags[bi].items.len();
        for i in 0..n {
            let it = self.bags[bi].items[i].clone();
            if WorldSim::give_item(p, &it) {
                let (bname, bcount, brarity, bkey) = (it.name.clone(), it.count, it.rarity, it.key.clone());
                self.ev(SimEvent::Pickup { id: p.id, name: bname, count: bcount, rarity: brarity });
                crate::sim_quest::on_pickup(self, p.id, &bkey);
            } else {
                left.push(it);
                blocked = true;
            }
        }
        self.bags[bi].items = left;
        if blocked {
            self.ev(SimEvent::System { text: "Inventory full — the rest stays in the chest.".into() });
        }
        if self.bags[bi].items.is_empty() {
            let bid = self.bags[bi].id;
            self.bags.retain(|b| b.id != bid);
        }
    }

    // ------------------------------------------------------------------
    // Projectiles
    // ------------------------------------------------------------------
    fn step_projectiles(&mut self) {
        let projs: Vec<Proj> = self.projs.drain(..).collect();
        let mut alive = Vec::with_capacity(projs.len());
        for pr0 in projs {
            let mut pr = pr0;
            pr.life -= DT;
            if pr.life <= 0.0 {
                continue;
            }
            let mut steps = 2;
            let mut dead = false;
            while steps > 0 && pr.life > 0.0 && !dead {
                steps -= 1;
                let (nx, ny) = normalize(pr.vx, pr.vy);
                pr.x += nx * pr.vx.abs() * DT / 2.0;
                pr.y += ny * pr.vy.abs() * DT / 2.0;
                let map = &self.zones[pr.zone as usize];
                if map.solid_at(pr.x as i32, pr.y as i32) {
                    dead = true;
                    break;
                }
                if pr.is_monster {
                    let (hit_pid, hdef, hdodge) = match self.players.iter().find(|pl| !pl.dead && pl.zone == pr.zone && dist(pl.x, pl.y, pr.x, pr.y) < 0.5 + 0.35) {
                        Some(pl) => (pl.id, pl.def, pl.dodge),
                        None => (0, 0.0, 0.0),
                    };
                    if hit_pid != 0 {
                        // hit player
                        let res = calc_damage(pr.atk, hdef, pr.mult, pr.crit, hdodge, &mut self.rng);
                        if !res.dodged {
                            if let Some(p2) = self.player_mut(hit_pid) {
                                p2.hp -= res.dmg;
                            }
                            self.ev(SimEvent::Damage { src: pr.owner, dst: hit_pid, amount: res.dmg as u32, crit: res.crit, kind: 4 });
                            self.note_player_hit(hit_pid, 0, pr.owner);
                            if self.player(hit_pid).map(|p2| p2.hp <= 0.0).unwrap_or(false) {
                                self.kill_player(hit_pid, pr.owner);
                            }
                        }
                        dead = true;
                    }
                } else {
                    let hit_mid = self.monsters.iter().find(|m| m.zone == pr.zone && m.hp > 0.0 && dist(m.x, m.y, pr.x, pr.y) < 0.5 + m.size * 0.5).map(|m| m.id);
                    if let Some(hid) = hit_mid {
                        // hit monster — find the owner player for the hook.
                        // op is a clone (borrow checker: hit_monster needs &mut
                        // self); kill_monster's in_players check routes xp/gold
                        // through player_mut to the real record.
                        if let Some(op) = self.player(pr.owner).cloned() {
                            let mut op = op;
                            if pr.aoe > 0.0 {
                                let targets: Vec<u32> = self.monsters.iter().filter(|m2| m2.zone == pr.zone && m2.hp > 0.0 && dist(m2.x, m2.y, pr.x, pr.y) <= pr.aoe).map(|m2| m2.id).collect();
                                for tid in targets {
                                    self.hit_monster(&mut op, tid, pr.mult, 0.0, 0.0, 0, 5);
                                }
                            } else {
                                self.hit_monster(&mut op, hid, pr.mult, 0.0, 0.0, 0, 5);
                            }
                        }
                        dead = true;
                    } else {
                        // no monster in the way: the shot can hit a player —
                        // arrows land on AI players (and anyone else standing
                        // there); the shooter never eats their own shot, and a
                        // party-mate is skipped: the bolt passes through the
                        // party wall and lands on whoever stands behind it
                        let owner_party = self.player(pr.owner).map(|p| p.party).unwrap_or(0);
                        let hit_pid = self.players.iter()
                            .filter(|pl| !pl.dead && pl.zone == pr.zone && pl.id != pr.owner && !(pl.party != 0 && pl.party == owner_party))
                            .find(|pl| dist(pl.x, pl.y, pr.x, pr.y) < 0.5 + 0.35)
                            .map(|pl| pl.id);
                        if let Some(hid) = hit_pid {
                            let (hdef, hdodge) = self.player(hid).map(|p| (p.def, p.dodge)).unwrap_or((0.0, 0.0));
                            let res = calc_damage(pr.atk, hdef, pr.mult, pr.crit, hdodge, &mut self.rng);
                            if !res.dodged {
                                if let Some(p2) = self.player_mut(hid) {
                                    p2.hp -= res.dmg;
                                }
                                self.ev(SimEvent::Damage { src: pr.owner, dst: hid, amount: res.dmg as u32, crit: res.crit, kind: 4 });
                                self.note_player_hit(hid, pr.owner, 0);
                                if self.player(hid).map(|p2| p2.hp <= 0.0).unwrap_or(false) {
                                    self.kill_player(hid, pr.owner);
                                }
                            }
                            dead = true;
                        }
                    }
                }
            }
            if !dead {
                alive.push(pr);
            }
        }
        self.projs = alive;
    }

    pub fn kill_player(&mut self, pid: u32, killer: u32) {
        let mut corpse: Option<(u32, f32, f32, Vec<Item>)> = None;
        if let Some(p) = self.player_mut(pid) {
            if p.dead {
                return;
            }
            p.dead = true;
            p.respawn_t = tier_perks(p.tier).respawn;
            p.open_npc = 0;
            p.trade = None;
            // AI-NPC corpse: a bot's carried inventory + equipped gear drops
            // into a loot pile at its feet for whoever kills it — the same
            // kill-pile path as monster drops (no new container). The bot
            // respawns empty-handed.
            if p.bot.is_some() {
                let mut items = std::mem::take(&mut p.inv);
                for e in p.eq.iter_mut() {
                    if let Some(it) = e.take() {
                        items.push(it);
                    }
                }
                if !items.is_empty() {
                    corpse = Some((p.zone, p.x, p.y, items));
                }
            }
        }
        self.ev(SimEvent::Death { id: pid });
        let drop_gear = corpse.is_some();
        if let Some((zone, x, y, items)) = corpse {
            let bid = self.next_id;
            self.bags.push(LootBag { id: bid, zone, x, y, kind: 0, ttl: GROUND_TTL, items });
            self.next_id += 1;
            self.ev(SimEvent::BagDrop { id: bid, killer, x, y });
        }
        if drop_gear {
            self.refresh_stats(pid);
        }
    }

    // ------------------------------------------------------------------
    // Monsters
    // ------------------------------------------------------------------
    fn step_monsters(&mut self) {
        // which zones need updates: any with players, or active boss, or bots
        let mut zone_active = [false; ZONE_COUNT];
        for p in &self.players {
            zone_active[p.zone as usize] = true;
        }
        for m in &self.monsters {
            if m.boss && m.hp > 0.0 {
                zone_active[m.zone as usize] = true;
            }
        }
        for z in 0..ZONE_COUNT {
            if !zone_active[z] {
                continue;
            }
            self.step_monsters_zone(z as u32);
        }
    }

    fn step_monsters_zone(&mut self, zone: u32) {
        for mid in self.monsters.iter().filter(|m| m.zone == zone && m.hp > 0.0).map(|m| m.id).collect::<Vec<u32>>() {
            let m0 = match self.monster(mid) {
                Some(m) => m.clone(),
                None => continue,
            };
            // poison tick
            if m0.poison_t > 0.0 {
                let dmg = m0.poison_dps * DT;
                if let Some(mm) = self.monster_mut(mid) {
                    mm.poison_t -= DT;
                    mm.hp -= dmg;
                }
                if let Some(mm) = self.monster(mid) {
                    if mm.hp <= 0.0 {
                        // poison kill: credit the last hitter if we have one.
                        // Resolve the killer's record (clone — the real record
                        // stays in players, so kill_monster's in_players check
                        // routes xp/gold through player_mut to it).
                        let killer = mm.target;
                        if let Some(kp) = self.player(killer).cloned() {
                            let mut kp = kp;
                            self.kill_monster(&mut kp, mid);
                        }
                        continue;
                    }
                }
            }
            let m = match self.monster(mid) {
                Some(m) => m.clone(),
                None => continue,
            };
            let md = match lf_rpg::monster(&m.key) {
                Some(d) => d,
                None => continue,
            };
            if m.stunned > 0.0 {
                if let Some(mm) = self.monster_mut(mid) {
                    mm.stunned -= DT;
                }
                continue;
            }
            // (slowed/stunned timers decay at end of loop)
            // ---- acquire target
            let mut target = m.target;
            if target == 0 || self.player(target).map(|p| p.dead || p.zone != zone).unwrap_or(true) {
                target = 0;
                // aggro nearest
                let mut bd = md.aggro;
                for p in &self.players {
                    if p.dead || p.zone != zone {
                        continue;
                    }
                    let d = dist(p.x, p.y, m.x, m.y);
                    if d < bd {
                        bd = d;
                        target = p.id;
                    }
                }
            }
            if let Some(mm) = self.monster_mut(mid) {
                mm.target = target;
                if target == 0 {
                    mm.idle_t += DT;
                } else {
                    mm.idle_t = 0.0;
                }
            }
            // ---- act
            if target != 0 {
                let ppos = self.player(target).map(|p| (p.x, p.y));
                if let Some((tx, ty)) = ppos {
                    let d = dist(tx, ty, m.x, m.y);
                    let m2 = self.monster(mid).unwrap().clone();
                    if d <= md.rge + 0.4 + 0.35 && m2.atk_cd <= 0.0 {
                        self.monster_attack(mid, target);
                    }
                    // special handling
                    self.monster_special(mid, target, d, &m2);
                    // move toward
                    let spd_mult = {
                        let mut s = 1.0;
                        if m2.slowed > 0.0 {
                            s *= 0.55;
                        }
                        if m2.enraged {
                            s *= 1.25;
                        }
                        s
                    };
                    if d > md.rge * 0.8 {
                        let (nx, ny) = normalize(tx - m.x, ty - m.y);
                        let map = &self.zones[zone as usize];
                        let (mx, my) = move_entity(map, m.x, m.y, nx * md.spd * spd_mult * DT, ny * md.spd * spd_mult * DT, m.size * 0.4);
                        if let Some(mm) = self.monster_mut(mid) {
                            mm.x = mx;
                            mm.y = my;
                        }
                    }
                    // leash
                    if d > md.aggro * 2.2 {
                        if let Some(mm) = self.monster_mut(mid) {
                            mm.target = 0;
                        }
                    }
                }
            } else {
                // wander
                let m2 = self.monster(mid).unwrap().clone();
                let wander_t = m2.wander_t - DT;
                if wander_t <= 0.0 || dist(m2.x, m2.y, m2.wander_x, m2.wander_y) < 0.6 {
                    let (wx, wy) = if let Some(w) = self.random_open_tile(zone, 6.0, m2.spawn_x, m2.spawn_y) {
                        w
                    } else {
                        (m2.spawn_x, m2.spawn_y)
                    };
                    let wt = 3.0 + self.rng.f32() * 5.0;
                    if let Some(mm) = self.monster_mut(mid) {
                        mm.wander_x = wx;
                        mm.wander_y = wy;
                        mm.wander_t = wt;
                    }
                } else {
                    let (nx, ny) = normalize(m2.wander_x - m2.x, m2.wander_y - m2.y);
                    let map = &self.zones[zone as usize];
                    let (mx, my) = move_entity(map, m2.x, m2.y, nx * md.spd * 0.5 * DT, ny * md.spd * 0.5 * DT, m2.size * 0.4);
                    if let Some(mm) = self.monster_mut(mid) {
                        mm.x = mx;
                        mm.y = my;
                    }
                }
                // regen when idle
                if self.monster(mid).map(|m| m.idle_t > 4.0 && !m.boss).unwrap_or(false) {
                    if let Some(mm) = self.monster_mut(mid) {
                        mm.hp = (mm.hp + mm.maxhp * 0.03 * DT).min(mm.maxhp);
                    }
                }
            }
            // timer decay (stunned/slowed handled here for all)
            if let Some(mm) = self.monster_mut(mid) {
                if mm.slowed > 0.0 {
                    mm.slowed -= DT;
                }
                mm.special_cd -= DT;
                mm.atk_cd -= DT;
            }
        }
    }

    fn monster_attack(&mut self, mid: u32, target: u32) {
        let m = match self.monster(mid) {
            Some(m) => m.clone(),
            None => return,
        };
        let md = match lf_rpg::monster(&m.key) {
            Some(d) => d,
            None => return,
        };
        let atk = m.atk * if m.enraged { 1.5 } else { 1.0 };
        if md.ranged {
            let p = match self.player(target) {
                Some(p) => p.clone(),
                None => return,
            };
            let (nx, ny) = normalize(p.x - m.x, p.y - m.y);
            self.projs.push(Proj {
                x: m.x,
                y: m.y,
                vx: nx * 9.0,
                vy: ny * 9.0,
                owner: mid,
                is_monster: true,
                atk,
                mult: 1.0,
                crit: 4.0,
                aoe: 0.0,
                kind: 3,
                life: md.rge / 9.0 + 0.2,
                zone: m.zone,
            });
        } else {
            let res = calc_damage(atk, self.player(target).map(|p| p.def).unwrap_or(0.0), 1.0, 4.0, self.player(target).map(|p| p.dodge).unwrap_or(0.0), &mut self.rng);
            if !res.dodged {
                if let Some(p) = self.player_mut(target) {
                    p.hp -= res.dmg;
                }
                self.ev(SimEvent::Damage { src: mid, dst: target, amount: res.dmg as u32, crit: res.crit, kind: 0 });
                self.note_player_hit(target, 0, mid);
                if md.special == SpecialKind::Drain {
                    let heal = res.dmg * 0.4;
                    if let Some(mm) = self.monster_mut(mid) {
                        mm.hp = (mm.hp + heal).min(mm.maxhp);
                    }
                }
                if self.player(target).map(|p| p.hp <= 0.0).unwrap_or(false) {
                    self.kill_player(target, mid);
                }
            }
        }
        if let Some(mm) = self.monster_mut(mid) {
            mm.atk_cd = 1.0 + m.size * 0.2;
        }
    }

    fn monster_special(&mut self, mid: u32, target: u32, d: f32, m2: &Monster) {
        let md = match lf_rpg::monster(&m2.key) {
            Some(d) => d,
            None => return,
        };
        if md.special == SpecialKind::None || md.special == SpecialKind::Bolt || md.special == SpecialKind::Drain {
            // enrage (non-boss)
            if md.special == SpecialKind::Enrage && !m2.enraged && m2.hp < m2.maxhp * 0.35 {
                if let Some(mm) = self.monster_mut(mid) {
                    mm.enraged = true;
                }
            }
            return;
        }
        // enrage thresholds
        let enrage_at = match md.special {
            SpecialKind::Enrage | SpecialKind::EnrageSummon => 0.35,
            _ => 0.0,
        };
        if enrage_at > 0.0 && !m2.enraged && m2.hp < m2.maxhp * enrage_at {
            if let Some(mm) = self.monster_mut(mid) {
                mm.enraged = true;
            }
            if m2.boss {
                self.ev(SimEvent::Boss { phase: 2, x: m2.x, y: m2.y, name: md.name.to_string() });
            }
        }
        // summons
        let summon_at = match md.special {
            SpecialKind::Summon => 0.5,
            SpecialKind::EnrageSummon => 0.35,
            _ => 0.0,
        };
        if summon_at > 0.0 && !m2.summon_done && m2.hp < m2.maxhp * summon_at && !md.summon_key.is_empty() {
            if let Some(mm) = self.monster_mut(mid) {
                mm.summon_done = true;
            }
            for _ in 0..2 {
                let ang = self.rng.f32() * TAU();
                let sx = m2.x + ang.cos() * 2.0;
                let sy = m2.y + ang.sin() * 2.0;
                if !self.zones[m2.zone as usize].solid_at(sx as i32, sy as i32) {
                    let depth = if m2.zone == 0 { 0.0 } else { ((m2.zone - 1) % 4) as f32 };
                    self.spawn_monster(m2.zone, md.summon_key, sx, sy, depth);
                }
            }
            return;
        }
        // timed specials
        if m2.special_cd > 0.0 {
            return;
        }
        match md.special {
            SpecialKind::Charge => {
                if (3.0..=9.0).contains(&d) {
                    let p = match self.player(target) {
                        Some(p) => p.clone(),
                        None => return,
                    };
                    let (nx, ny) = normalize(p.x - m2.x, p.y - m2.y);
                    let map = &self.zones[m2.zone as usize];
                    let (mx, my) = move_entity(map, m2.x, m2.y, nx * 3.5, ny * 3.5, m2.size * 0.4);
                    let atk = m2.atk * 1.6;
                    let res = calc_damage(atk, p.def, 1.0, 5.0, p.dodge, &mut self.rng);
                    if let Some(mm) = self.monster_mut(mid) {
                        mm.x = mx;
                        mm.y = my;
                        mm.special_cd = 8.0;
                    }
                    if !res.dodged {
                        if let Some(p2) = self.player_mut(target) {
                            p2.hp -= res.dmg;
                        }
                        self.ev(SimEvent::Damage { src: mid, dst: target, amount: res.dmg as u32, crit: res.crit, kind: 6 });
                        self.note_player_hit(target, 0, mid);
                        if self.player(target).map(|p2| p2.hp <= 0.0).unwrap_or(false) {
                            self.kill_player(target, mid);
                        }
                    }
                }
            }
            SpecialKind::Breath => {
                if d <= 5.0 {
                    let ang = face_from_vec(self.player(target).map(|p| p.x - m2.x).unwrap_or(0.0), self.player(target).map(|p| p.y - m2.y).unwrap_or(0.0));
                    let hit: Vec<u32> = self.players.iter().filter(|p| {
                        !p.dead && p.zone == m2.zone && dist(p.x, p.y, m2.x, m2.y) <= 5.0 && {
                            let a2 = face_from_vec(p.x - m2.x, p.y - m2.y);
                            let da = (a2 - ang).abs();
                            let da = if da > std::f32::consts::PI { TAU() - da } else { da };
                            da < std::f32::consts::FRAC_PI_3
                        }
                    }).map(|p| p.id).collect();
                    for pid2 in hit {
                        let (def2, dodge2) = self.player(pid2).map(|p| (p.def, p.dodge)).unwrap_or((0.0, 0.0));
                        let res = calc_damage(m2.atk * 1.2, def2, 1.0, 5.0, dodge2, &mut self.rng);
                        if res.dodged {
                            continue;
                        }
                        if let Some(p2) = self.player_mut(pid2) {
                            p2.hp -= res.dmg;
                        }
                        self.ev(SimEvent::Damage { src: mid, dst: pid2, amount: res.dmg as u32, crit: res.crit, kind: 7 });
                        self.note_player_hit(pid2, 0, mid);
                        if self.player(pid2).map(|p| p.hp <= 0.0).unwrap_or(false) {
                            self.kill_player(pid2, mid);
                        }
                    }
                    if let Some(mm) = self.monster_mut(mid) {
                        mm.special_cd = 6.0;
                    }
                }
            }
            SpecialKind::Slam => {
                if d <= 3.0 {
                    let hit: Vec<u32> = self.players.iter().filter(|p| !p.dead && p.zone == m2.zone && dist(p.x, p.y, m2.x, m2.y) <= 2.6).map(|p| p.id).collect();
                    for pid2 in hit {
                        let (def2, dodge2) = self.player(pid2).map(|p| (p.def, p.dodge)).unwrap_or((0.0, 0.0));
                        let res = calc_damage(m2.atk * 1.4, def2, 1.0, 5.0, dodge2, &mut self.rng);
                        if res.dodged {
                            continue;
                        }
                        if let Some(p2) = self.player_mut(pid2) {
                            p2.hp -= res.dmg;
                        }
                        self.ev(SimEvent::Damage { src: mid, dst: pid2, amount: res.dmg as u32, crit: res.crit, kind: 8 });
                        self.note_player_hit(pid2, 0, mid);
                        if self.player(pid2).map(|p| p.hp <= 0.0).unwrap_or(false) {
                            self.kill_player(pid2, mid);
                        }
                    }
                    if let Some(mm) = self.monster_mut(mid) {
                        mm.special_cd = 7.0;
                    }
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Buffs / pickup / gathering
    // ------------------------------------------------------------------
    fn step_buffs_and_pickup(&mut self) {
        // monster poison visuals already handled; player respawn
        let mut respawned: Vec<u32> = Vec::new();
        for p in self.players.iter_mut() {
            if p.dead {
                p.respawn_t -= DT;
                if p.respawn_t <= 0.0 {
                    let (z, x, y) = p.respawn;
                    p.dead = false;
                    p.zone = z;
                    p.x = x;
                    p.y = y;
                    p.last_pos = (x, y);
                    p.hp = p.maxhp;
                    p.mp = p.maxmp;
                    p.target = 0;
                    respawned.push(p.id);
                }
            }
        }
        for id in respawned {
            self.ev(SimEvent::Respawn { id });
        }
        // gather progress + pickup
        for id in self.players.iter().map(|p| p.id).collect::<Vec<u32>>() {
            self.tick_gather_and_pickup(id);
        }
        // ground ttl
        self.ground.retain_mut(|g| {
            g.ttl -= DT;
            g.ttl > 0.0
        });
        // bag ttl (kill piles expire like ground drops; chests are long-lived)
        self.bags.retain_mut(|b| {
            b.ttl -= DT;
            b.ttl > 0.0
        });
    }

    /// gather progress + walk-over pickup for one player (id-based so borrows stay disjoint)
    fn tick_gather_and_pickup(&mut self, pid: u32) {
        let i = match self.players.iter().position(|p| p.id == pid) {
            Some(i) => i,
            None => return,
        };
        self.with_player(i, |sim, p| {
            if p.gather_node != 0 && !p.dead {
                let nid = p.gather_node;
                let nd = sim.nodes.iter().find(|n| n.id == nid).map(|n| (n.id, n.zone, n.x, n.y, n.uses, n.ty));
                if let Some((nid2, nzone, nx, ny, nuses, nty)) = nd {
                    if nzone == p.zone && nuses > 0 && dist(nx as f32 + 0.5, ny as f32 + 0.5, p.x, p.y) < 2.0 {
                        p.gather_t += DT / 1.2;
                        if p.gather_t >= 1.0 {
                            p.gather_t = 0.0;
                            let key = node_key(nty);
                            let name = item_def(key).name.to_string();
                            let mut depleted = false;
                            let mut got = 0u32;
                            if let Some(nn) = sim.nodes.iter_mut().find(|n| n.id == nid2) {
                                nn.uses -= 1;
                                got = 1 + sim.rng.range(0, 2);
                                if nn.uses == 0 {
                                    nn.respawn_t = 60.0;
                                    depleted = true;
                                }
                            }
                            for _ in 0..got {
                                let it = item(key);
                                if WorldSim::give_item(p, &it) {
                                    crate::sim_quest::on_pickup(sim, p.id, key);
                                }
                            }
                            if depleted {
                                sim.ev(SimEvent::NodeDepleted { x: nx, y: ny, zone: nzone });
                            }
                            sim.ev(SimEvent::Gather { x: nx, y: ny, pct: 100, name, done: true });
                        } else {
                            let pct = (p.gather_t * 100.0) as u8;
                            sim.ev(SimEvent::Gather { x: nx, y: ny, pct, name: item_def(node_key(nty)).name.to_string(), done: false });
                        }
                    } else {
                        p.gather_node = 0;
                        p.gather_t = 0.0;
                    }
                }
            }
            // walk-over pickup
            if !p.dead && p.inv.len() < tier_perks(p.tier).inv_size {
                let pr = tier_perks(p.tier).pickup_r;
                let mut take: Vec<usize> = Vec::new();
                for (gi, g) in sim.ground.iter().enumerate() {
                    if g.zone == p.zone && dist(g.x, g.y, p.x, p.y) < pr {
                        take.push(gi);
                    }
                }
                for gi in take.into_iter().rev() {
                    let g = sim.ground.remove(gi);
                    let (gname, gcount, grarity, gkey) = (g.item.name.clone(), g.item.count, g.item.rarity, g.item.key.clone());
                    if WorldSim::give_item(p, &g.item) {
                        sim.ev(SimEvent::Pickup { id: p.id, name: gname, count: gcount, rarity: grarity });
                        crate::sim_quest::on_pickup(sim, p.id, &gkey);
                    } else {
                        sim.ground.insert(gi, g); // inv full — leave it
                    }
                }
            }
        });
    }

    fn step_nodes(&mut self) {
        let mut respawn: Vec<(i32, i32, u32)> = Vec::new();
        for n in self.nodes.iter_mut() {
            if n.uses == 0 && n.respawn_t > 0.0 {
                n.respawn_t -= DT;
                if n.respawn_t <= 0.0 {
                    respawn.push((n.x, n.y, n.zone));
                }
            }
        }
        for (x, y, z) in respawn {
            if let Some(nn) = self.nodes.iter_mut().find(|n| n.x == x && n.y == y && n.zone == z) {
                nn.uses = 3 + self.rng.range(0, 3);
            }
            self.ev(SimEvent::NodeRespawn { x, y, zone: z });
        }
    }

    fn step_buildings(&mut self) {
        let mut i = 0;
        while i < self.buildings.len() {
            let b = self.buildings[i].clone();
            if b.ttl > 0.0 {
                if let Some(bb) = self.buildings.get_mut(i) {
                    bb.ttl -= DT;
                }
                if self.buildings[i].ttl <= 0.0 {
                    self.unbuild(i);
                    continue;
                }
            }
            i += 1;
        }
    }

    fn unbuild(&mut self, i: usize) {
        let b = self.buildings[i].clone();
        if b.solid {
            if let Some(ix) = self.zones[b.zone as usize].idx(b.x, b.y) {
                let solid = &mut self.zones[b.zone as usize].solid;
                solid[ix] = 0;
            }
        }
        self.buildings.swap_remove(i);
        self.ev(SimEvent::BuildBreak { x: b.x, y: b.y });
    }

    fn step_listings(&mut self) {
        let mut i = 0;
        while i < self.auction.len() {
            self.auction[i].t -= DT;
            if self.auction[i].t <= 0.0 {
                let l = self.auction[i].clone();
                if l.bidder != 0 && l.bid > 0 {
                    // sell to highest bidder
                    let fee = ah_fee(l.bid);
                    if let Some(o) = self.player_mut(l.owner) {
                        o.gold += l.bid - fee;
                    }
                    if let Some(b) = self.player_mut(l.bidder) {
                        b.gold -= l.bid;
                        Self::give_item(b, &l.item);
                    }
                    self.ev(SimEvent::AhSold { owner: l.owner, name: l.item.name.clone(), count: l.item.count, price: l.bid });
                } else {
                    // return to owner
                    if let Some(o) = self.player_mut(l.owner) {
                        Self::give_item(o, &l.item);
                    }
                }
                self.auction.swap_remove(i);
                continue;
            }
            i += 1;
        }
        let mut i = 0;
        while i < self.merchant.len() {
            self.merchant[i].t -= DT;
            if self.merchant[i].t <= 0.0 {
                let l = self.merchant[i].clone();
                if let Some(o) = self.player_mut(l.owner) {
                    Self::give_item(o, &l.item);
                }
                self.merchant.swap_remove(i);
                continue;
            }
            i += 1;
        }
    }

    fn step_boss_cycle(&mut self) {
        if self.wb.active {
            // boss alive?
            let alive = self.monsters.iter().any(|m| m.key == WORLD_BOSS && m.hp > 0.0);
            if !alive {
                self.wb.active = false;
                self.wb.announced = false;
                self.wb.t = WORLD_BOSS_INTERVAL;
            }
            return;
        }
        self.wb.t -= DT;
        let arena = self.zones[0].town.as_ref().map(|t| (t.arena_center.0 as f32 + 0.5, t.arena_center.1 as f32 + 0.5)).unwrap_or((240.0, 40.0));
        if !self.wb.announced && self.wb.t <= WORLD_BOSS_ANNOUNCE {
            self.wb.announced = true;
            self.ev(SimEvent::Boss { phase: 0, x: arena.0, y: arena.1, name: "ZARTHUL THE UNDYING".into() });
        }
        if self.wb.t <= 0.0 {
            self.spawn_monster(0, WORLD_BOSS, arena.0, arena.1, 2.0);
            self.wb.active = true;
            self.ev(SimEvent::Boss { phase: 1, x: arena.0, y: arena.1, name: "ZARTHUL THE UNDYING".into() });
        }
    }

    fn step_respawns(&mut self) {
        for m in self.monsters.iter_mut() {
            if m.hp <= 0.0 && m.respawn_t > 0.0 {
                m.respawn_t -= DT;
                if m.respawn_t <= 0.0 {
                    m.hp = m.maxhp;
                    m.x = m.spawn_x;
                    m.y = m.spawn_y;
                    m.target = 0;
                    m.enraged = false;
                    m.summon_done = false;
                    m.stunned = 0.0;
                    m.slowed = 0.0;
                    m.poison_t = 0.0;
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Anti-cheat
    // ------------------------------------------------------------------
    fn step_anticheat(&mut self) {
        let nplayers = self.players.len();
        for i in 0..nplayers {
            let (pid, warn_move, warn_atk) = {
                let p = &mut self.players[i];
                if p.ac_banned || p.gm {
                    continue;
                }
                // speed check
                let moved = dist(p.last_pos.0, p.last_pos.1, p.x, p.y);
                p.last_pos = (p.x, p.y);
                let max_move = p.move_speed() / SIM_HZ as f32 * 1.9 + 0.02;
                let mut wm = false;
                let mut wa = false;
                if !p.dead && moved > max_move {
                    p.ac_viol += 1.0;
                    if p.ac_viol > 4.0 {
                        wm = true;
                        p.ac_viol = 0.0;
                    }
                } else {
                    p.ac_viol = (p.ac_viol - DT).max(0.0);
                }
                // attack rate
                if p.ac_atk > 9.0 {
                    wa = true;
                    p.ac_atk = 0.0;
                }
                // freeze countdown handled in movement
                if p.ac_frozen > 0.0 {
                    p.ac_frozen -= DT;
                    if p.ac_frozen <= 0.0 {
                        let (z, x, y) = p.respawn;
                        p.zone = z;
                        p.x = x;
                        p.y = y;
                        p.last_pos = (x, y);
                    }
                }
                (p.id, wm, wa)
            };
            if warn_move {
                self.warn_player(pid, "Suspicious movement detected.", 1);
            }
            if warn_atk {
                self.warn_player(pid, "Attack rate exceeds human limits.", 1);
            }
        }
    }

    fn warn_player(&mut self, pid: u32, text: &str, n: u32) {
        let (warns, name) = match self.player(pid) {
            Some(p) => (p.ac_warn + n, p.name.clone()),
            None => return,
        };
        self.ev(SimEvent::Warn { id: pid, text: format!("[AC] {} (warning {})", text, warns) });
        if let Some(p2) = self.player_mut(pid) {
            p2.ac_warn = warns;
            if warns >= 3 && warns < 6 {
                p2.ac_frozen = 30.0;
            }
            if warns >= 6 {
                p2.ac_banned = true;
            }
        }
        if warns >= 3 && warns < 6 {
            self.ev(SimEvent::System { text: format!("{} frozen for 30s (anti-cheat).", name) });
        }
        if warns >= 6 {
            self.ev(SimEvent::System { text: format!("{} BANNED for anti-cheat violations.", name) });
        }
    }

    /// snapshot of a player for saving
    pub fn char_snapshot(&self, pid: u32) -> Option<CharSave> {
        self.player(pid).map(crate::save::player_to_save)
    }

    pub fn is_gm(&self, pid: u32) -> bool {
        self.player(pid).map(|p| p.gm).unwrap_or(false)
    }
}

fn TAU() -> f32 {
    std::f32::consts::PI * 2.0
}

// ---------------------------------------------------------------------------
// Premium account tiers — extra rates & perks
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug)]
pub struct TierPerks {
    pub name: &'static str,
    pub xp_rate: f32,      // xp gained multiplier
    pub gold_rate: f32,    // gold gained multiplier
    pub inv_size: usize,   // inventory slots
    pub merchant_max: usize, // player-shop listings
    pub ah_fee_disc: f32,  // auction fee discount (0..1)
    pub pickup_r: f32,     // auto-pickup radius (tiles)
    pub respawn: f32,      // respawn delay (s)
    pub quest_cap: usize,  // simultaneous active quests
    pub power_disc: f32,   // power-up store discount (0..1)
    pub gather_bonus: f32, // extra gather yield chance
}

pub fn tier_perks(tier: u32) -> TierPerks {
    match tier.min(3) {
        0 => TierPerks { name: "Free", xp_rate: 1.0, gold_rate: 1.0, inv_size: INV_SIZE, merchant_max: MERCHANT_MAX_LISTINGS, ah_fee_disc: 0.0, pickup_r: 0.55, respawn: 5.0, quest_cap: QUEST_CAP, power_disc: 0.0, gather_bonus: 0.0 },
        1 => TierPerks { name: "Gold", xp_rate: 1.25, gold_rate: 1.5, inv_size: 24, merchant_max: 12, ah_fee_disc: 0.25, pickup_r: 0.85, respawn: 3.0, quest_cap: QUEST_CAP + 2, power_disc: 0.10, gather_bonus: 0.25 },
        2 => TierPerks { name: "Platinum", xp_rate: 1.5, gold_rate: 2.0, inv_size: 28, merchant_max: 16, ah_fee_disc: 0.5, pickup_r: 1.15, respawn: 2.0, quest_cap: QUEST_CAP + 4, power_disc: 0.20, gather_bonus: 0.5 },
        _ => TierPerks { name: "Diamond", xp_rate: 2.0, gold_rate: 3.0, inv_size: 32, merchant_max: 24, ah_fee_disc: 0.75, pickup_r: 1.5, respawn: 1.0, quest_cap: QUEST_CAP + 8, power_disc: 0.30, gather_bonus: 1.0 },
    }
}

/// premium tier price in gold (demo "cash" — real-money hook lives in the server)
pub fn tier_price(tier: u32) -> u32 {
    match tier.min(3) {
        0 => 0,
        1 => 500,
        2 => 1500,
        _ => 4000,
    }
}

pub fn node_key(ty: u8) -> &'static str {
    match ty {
        N_WOOD => "wood",
        N_STONE => "stone",
        N_IRON => "iron",
        N_HERB => "herb",
        N_SLIME => "slime_gel",
        N_GEM => "gem",
        _ => "wood",
    }
}

// ---------------------------------------------------------------------------
// Mounts & running
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    /// Find a horizontal lane of >= 26 consecutive open tiles so distance
    /// tests can move in a straight line without walls clipping the measure.
    fn open_lane(sim: &WorldSim) -> Option<(f32, f32)> {
        for z in 0..sim.zones.len() {
            let map = &sim.zones[z];
            for ty in 4..(map.h - 4) {
                let mut run_start: Option<i32> = None;
                for tx in 4..(map.w - 4) {
                    if map.solid_at(tx, ty) {
                        run_start = None;
                        continue;
                    }
                    let rs = *run_start.get_or_insert(tx);
                    if tx - rs + 1 >= 26 {
                        return Some((((rs + tx) as f32) / 2.0 + 0.5, ty as f32 + 0.5));
                    }
                }
            }
        }
        None
    }

    fn rider_sim() -> (WorldSim, u32) {
        let mut sim = WorldSim::new(1337, "mounts");
        let pid = sim.spawn_player("rider".into(), 0, 1, 0, None);
        (sim, pid)
    }

    #[test]
    fn move_speed_scales_with_mount_and_run() {
        let (mut sim, pid) = rider_sim();
        let base = sim.player(pid).unwrap().spd;
        assert!((sim.player(pid).unwrap().move_speed() - base).abs() < 1e-4);
        sim.player_mut(pid).unwrap().mount = 1;
        // ridden: the run toggle is the gait switch — walking pace, then gallop
        assert!((sim.player(pid).unwrap().move_speed() - base * 1.5).abs() < 1e-4);
        sim.player_mut(pid).unwrap().running = true;
        assert!((sim.player(pid).unwrap().move_speed() - base * 3.0).abs() < 1e-4);
        sim.player_mut(pid).unwrap().mount = 0;
        assert!((sim.player(pid).unwrap().move_speed() - base * 2.0).abs() < 1e-4);
    }

    #[test]
    fn mounted_run_distances_scale() {
        let (mut sim, pid) = rider_sim();
        let (lx, ly) = open_lane(&sim).expect("an open lane somewhere");
        let base = sim.player(pid).unwrap().spd;
        let mut dist = |mount: u8, running: bool| -> f32 {
            {
                let p = sim.player_mut(pid).unwrap();
                p.x = lx;
                p.y = ly;
                p.mount = mount;
                p.running = running;
                p.inp = Input { dx: 1, dy: 0 };
                p.last_pos = (p.x, p.y);
            }
            for _ in 0..8 {
                sim.step_movement();
            }
            sim.player(pid).unwrap().x - lx
        };
        let foot = dist(0, false);
        let horse = dist(1, false);
        let runner = dist(0, true);
        let both = dist(1, true);
        let expect = |mult: f32| base * mult / 30.0 * 8.0;
        assert!((foot - expect(1.0)).abs() < 0.05, "foot {foot} vs {}", expect(1.0));
        // ridden: walking pace, then gallop — RUN_MULT never stacks on the mount
        assert!((horse - expect(1.5)).abs() < 0.05, "horse {horse} vs {}", expect(1.5));
        assert!((runner - expect(2.0)).abs() < 0.05, "runner {runner} vs {}", expect(2.0));
        assert!((both - expect(3.0)).abs() < 0.05, "both {both} vs {}", expect(3.0));
    }

    #[test]
    fn mounted_movement_does_not_trip_anticheat() {
        let (mut sim, pid) = rider_sim();
        let (lx, ly) = open_lane(&sim).expect("an open lane somewhere");
        {
            let p = sim.player_mut(pid).unwrap();
            p.x = lx;
            p.y = ly;
            p.mount = 1;
            p.running = true;
            p.inp = Input { dx: 1, dy: 0 };
            p.last_pos = (p.x, p.y);
        }
        for _ in 0..8 {
            sim.step_movement();
            sim.step_anticheat();
        }
        let p = sim.player(pid).unwrap();
        assert!(p.x > lx + 1.0, "player did not move (x={})", p.x);
        assert!(p.ac_viol < 1.0, "mounted+run movement flagged: viol={}", p.ac_viol);
    }

    #[test]
    fn set_mount_validates_and_announces() {
        let (mut sim, pid) = rider_sim();
        sim.do_set_mount(0, 1);
        assert_eq!(sim.player(pid).unwrap().mount, 1);
        let evs = sim.drain_events();
        assert!(
            matches!(evs.last(), Some(SimEvent::System { text }) if text.ends_with("mounts a horse.")),
            "events: {evs:?}"
        );
        // unknown id: rejected, still mounted
        sim.do_set_mount(0, 200);
        assert_eq!(sim.player(pid).unwrap().mount, 1);
        // dismount
        sim.do_set_mount(0, 0);
        assert_eq!(sim.player(pid).unwrap().mount, 0);
    }

    #[test]
    fn set_run_toggles() {
        let (mut sim, pid) = rider_sim();
        sim.do_set_run(0, 1);
        assert!(sim.player(pid).unwrap().running);
        sim.do_set_run(0, 0);
        assert!(!sim.player(pid).unwrap().running);
    }

    /// mounting breaks the run toggle (you can't ride at a run); while ridden
    /// the toggle switches gait walk <-> gallop; dismounting keeps the flag so
    /// the foot run resumes.
    #[test]
    fn mount_run_toggle_is_a_gait_switch() {
        let (mut sim, pid) = rider_sim();
        sim.do_set_run(0, 1);
        assert!(sim.player(pid).unwrap().running);
        sim.do_set_mount(0, 1);
        let p = sim.player(pid).unwrap();
        assert!(!p.running, "mounting kept the run flag");
        let ratio = p.move_speed() / p.spd;
        assert!((ratio - 1.5).abs() < 1e-4, "walk pace {ratio} vs 1.5");
        // gallop: the run toggle while ridden announces a gallop, not a run
        sim.do_set_run(0, 1);
        let evs = sim.drain_events();
        assert!(
            matches!(evs.last(), Some(SimEvent::System { text }) if text.ends_with("breaks into a gallop!")),
            "events: {evs:?}"
        );
        let p = sim.player(pid).unwrap();
        assert!(p.running);
        let ratio = p.move_speed() / p.spd;
        assert!((ratio - 3.0).abs() < 1e-4, "gallop {ratio} vs 3.0");
        // dismount: the flag survives — the foot run resumes
        sim.do_set_mount(0, 0);
        let p = sim.player(pid).unwrap();
        assert!(p.running);
        let ratio = p.move_speed() / p.spd;
        assert!((ratio - 2.0).abs() < 1e-4, "foot run {ratio} vs 2.0");
    }

    /// LOOT sweeps the ground drops within 2.5 tiles — nearest first — while
    /// the walk-over pickup only covers the tiny tier radius. Far and other-
    /// zone drops stay; the pickup events fire nearest-first.
    #[test]
    fn do_loot_sweeps_nearby_ground_drops() {
        let (mut sim, pid) = rider_sim();
        let (px, py, zone) = {
            let p = sim.player(pid).unwrap();
            (p.x, p.y, p.zone)
        };
        sim.ground.push(GroundItem { x: px + 1.0, y: py, item: item("wood"), zone, ttl: GROUND_TTL });
        sim.ground.push(GroundItem { x: px + 2.0, y: py, item: item("stone"), zone, ttl: GROUND_TTL });
        sim.ground.push(GroundItem { x: px + 10.0, y: py, item: item("iron"), zone, ttl: GROUND_TTL });
        sim.ground.push(GroundItem { x: px + 1.0, y: py, item: item("herb"), zone: zone + 1, ttl: GROUND_TTL });
        sim.drain_events();
        let i = sim.players.iter().position(|p| p.id == pid).unwrap();
        sim.with_player(i, |sim, p| sim.do_loot(p));
        let p = sim.player(pid).unwrap();
        assert!(p.inv.iter().any(|it| it.key == "wood"), "near drop 1 missing");
        assert!(p.inv.iter().any(|it| it.key == "stone"), "near drop 2 missing");
        assert_eq!(sim.ground.len(), 2, "far + other-zone drops must stay");
        // nearest-first: wood (1.0) before stone (2.0)
        let evs = sim.drain_events();
        let pickups: Vec<String> = evs
            .iter()
            .filter_map(|e| match e {
                SimEvent::Pickup { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        let wood = item("wood").name;
        assert_eq!(pickups.first(), Some(&wood), "pickup order {pickups:?}");
    }

    #[test]
    fn do_loot_with_nothing_nearby_says_so() {
        let (mut sim, pid) = rider_sim();
        sim.drain_events();
        let i = sim.players.iter().position(|p| p.id == pid).unwrap();
        sim.with_player(i, |sim, p| sim.do_loot(p));
        let evs = sim.drain_events();
        assert!(
            matches!(evs.last(), Some(SimEvent::System { text }) if text == "Nothing to loot nearby."),
            "events: {evs:?}"
        );
    }

    /// kill piles: monster drops pool into ONE LootBag instead of scattering
    /// ground items — a guaranteed-drop boss (chance 1.0 entries) must leave
    /// the ground empty and a non-empty pile behind.
    #[test]
    fn kill_pools_drops_into_one_bag() {
        let (mut sim, pid) = rider_sim();
        let (px, py, zone) = {
            let p = sim.player(pid).unwrap();
            (p.x, p.y, p.zone)
        };
        let mid = sim.spawn_monster(zone, "boss_gromlok", px + 1.0, py, 0.0);
        sim.drain_events();
        for _ in 0..6 {
            if sim.monster(mid).map(|m| m.hp <= 0.0).unwrap_or(true) {
                break;
            }
            let mut op = sim.player(pid).cloned().unwrap();
            sim.hit_monster(&mut op, mid, 99.0, 0.0, 0.0, 0, 5);
        }
        assert!(sim.ground.is_empty(), "drops must pool into a bag, not the ground");
        let piles = sim.bags.iter().filter(|b| b.zone == zone && b.kind == 0).collect::<Vec<_>>();
        assert!(!piles.is_empty(), "the kill must leave a pile");
        assert!(piles.iter().all(|b| !b.items.is_empty()), "no empty piles");
    }

    /// world gen: every zone gets its deterministic treasure chest
    #[test]
    fn gen_chests_places_one_chest_per_zone() {
        let sim = rider_sim().0;
        let chests = sim.bags.iter().filter(|b| b.kind == 1).count();
        assert_eq!(chests, ZONE_COUNT as usize);
    }

    /// LOOT sweeps nearby treasure bags too — a whole pile per bag, the emptied
    /// bag removed; the far bag stays.
    #[test]
    fn do_loot_sweeps_nearby_bags_too() {
        let (mut sim, pid) = rider_sim();
        let (px, py, zone) = {
            let p = sim.player(pid).unwrap();
            (p.x, p.y, p.zone)
        };
        sim.bags.push(LootBag { id: 900, zone, x: px + 1.0, y: py, kind: 0, ttl: GROUND_TTL, items: vec![item("wood"), item("stone")] });
        sim.bags.push(LootBag { id: 901, zone, x: px + 10.0, y: py, kind: 1, ttl: GROUND_TTL, items: vec![item("iron")] });
        sim.drain_events();
        let i = sim.players.iter().position(|p| p.id == pid).unwrap();
        sim.with_player(i, |sim, p| sim.do_loot(p));
        let p = sim.player(pid).unwrap();
        assert!(p.inv.iter().any(|it| it.key == "wood"), "pile item 1 missing");
        assert!(p.inv.iter().any(|it| it.key == "stone"), "pile item 2 missing");
        assert!(sim.bags.iter().all(|b| b.id != 900), "emptied bag 900 must go");
        assert!(sim.bags.iter().any(|b| b.id == 901), "far bag 901 must stay");
    }

    /// M_LOOT_BAG takes one bag's whole pile; an emptied bag is removed.
    #[test]
    fn do_loot_bag_takes_the_whole_pile() {
        let (mut sim, pid) = rider_sim();
        let (px, py, zone) = {
            let p = sim.player(pid).unwrap();
            (p.x, p.y, p.zone)
        };
        sim.bags.push(LootBag { id: 910, zone, x: px, y: py, kind: 1, ttl: GROUND_TTL, items: vec![item("iron"), item("gem")] });
        sim.drain_events();
        let i = sim.players.iter().position(|p| p.id == pid).unwrap();
        sim.with_player(i, |sim, p| sim.do_loot_bag(p, 910));
        let p = sim.player(pid).unwrap();
        assert!(p.inv.iter().any(|it| it.key == "iron"));
        assert!(p.inv.iter().any(|it| it.key == "gem"));
        assert!(sim.bags.iter().all(|b| b.id != 910), "emptied bag is removed");
    }

    /// enemy NPCs: humanoid hostiles spawn across the whole map — every zone
    /// carries at least one pack, the overworld the biggest.
    #[test]
    fn enemy_npcs_spawn_across_the_map() {
        let sim = rider_sim().0;
        for z in 0..sim.zones.len() {
            let foes = sim.monsters.iter().filter(|m| m.zone == z as u32 && m.humanoid).count();
            assert!(foes > 0, "zone {z} has no enemy NPCs");
        }
        let over = sim.monsters.iter().filter(|m| m.zone == 0 && m.humanoid).count();
        assert!(over >= 10, "overworld enemy NPCs: {over}");
    }

    /// killing an enemy NPC drops the inventory it carries (gear + potions,
    /// 100% rolls) into a loot pile for the killer.
    #[test]
    fn enemy_npc_kill_drops_their_inventory() {
        let (mut sim, pid) = rider_sim();
        let (px, py, zone) = {
            let p = sim.player(pid).unwrap();
            (p.x, p.y, p.zone)
        };
        let mid = sim.spawn_monster(zone, "foe_marauder", px + 1.0, py, 0.0);
        assert!(sim.monster(mid).unwrap().humanoid);
        sim.drain_events();
        for _ in 0..6 {
            if sim.monster(mid).map(|m| m.hp <= 0.0).unwrap_or(true) {
                break;
            }
            let mut op = sim.player(pid).cloned().unwrap();
            sim.hit_monster(&mut op, mid, 99.0, 0.0, 0.0, 0, 5);
        }
        let piles = sim.bags.iter().filter(|b| b.zone == zone && b.kind == 0).collect::<Vec<_>>();
        assert!(!piles.is_empty(), "the kill must leave a pile");
        let bag = piles.into_iter().find(|b| !b.items.is_empty()).unwrap();
        assert!(bag.items.iter().any(|i| i.key == "sword_wood"), "gear inventory missing: {:?}", bag.items);
        assert!(bag.items.iter().any(|i| i.key == "potion_hp1"), "potion inventory missing: {:?}", bag.items);
    }

    /// AI-NPC corpse: killing a bot drops its carried inventory + equipped
    /// gear into a loot pile at its feet — the killer loots it; the bot
    /// respawns empty-handed.
    #[test]
    fn bot_corpse_drops_their_inventory() {
        let (mut sim, pid) = rider_sim();
        let (px, py, zone) = {
            let p = sim.player(pid).unwrap();
            (p.x, p.y, p.zone)
        };
        let bid = sim.spawn_player("lootbot".into(), 0, 1, 0, None);
        let brain = crate::sim_bot::BotBrain::new(0, &mut sim.rng);
        {
            let p = sim.player_mut(bid).unwrap();
            p.x = px + 1.0;
            p.y = py;
            p.bot = Some(brain);
            p.inv.push(item("potion_hp1"));
            p.eq[0] = Some(item("sword_iron"));
        }
        sim.drain_events();
        sim.kill_player(bid, pid);
        let piles = sim.bags.iter().filter(|b| b.zone == zone && b.kind == 0).collect::<Vec<_>>();
        assert!(!piles.is_empty(), "the kill must leave a pile");
        let bag = piles.into_iter().find(|b| !b.items.is_empty()).unwrap();
        assert!(bag.items.iter().any(|i| i.key == "potion_hp1"), "carried item missing: {:?}", bag.items);
        assert!(bag.items.iter().any(|i| i.key == "sword_iron"), "equipped gear missing: {:?}", bag.items);
        // the bot respawns empty-handed
        let p = sim.player(bid).unwrap();
        assert!(p.inv.is_empty(), "the bot kept its inventory");
        assert!(p.eq.iter().all(|e| e.is_none()), "the bot kept its gear");
    }

    // ---- aggro + retaliation ------------------------------------------------

    /// a monster the player hits answers back: the hit aggros it (target =
    /// attacker) and — with atk_cd actually decaying — it keeps swinging
    #[test]
    fn monster_fights_back_when_attacked() {
        let (mut sim, pid) = rider_sim();
        let (lx, ly) = open_lane(&sim).expect("an open lane somewhere");
        {
            let p = sim.player_mut(pid).unwrap();
            p.x = lx;
            p.y = ly;
            p.def = 0.0;
            p.dodge = 0.0;
        }
        let mid = sim.spawn_monster(0, "slime", lx + 1.2, ly, 0.0);
        // one swing lands — the monster aggros its attacker
        let mut op = sim.player(pid).cloned().unwrap();
        sim.hit_monster(&mut op, mid, 1.0, 0.0, 0.0, 0, 1);
        assert_eq!(sim.monster(mid).unwrap().target, pid, "the hit must aggro the monster");
        // it answers: 4 s of sim time — more than one volley (atk_cd ~1.16)
        let hp0 = sim.player(pid).unwrap().hp;
        for _ in 0..120 {
            sim.step();
        }
        let hp1 = sim.player(pid).unwrap().hp;
        assert!(hp1 < hp0, "the aggroed monster must attack back: {} -> {}", hp0, hp1);
    }

    /// no swing needed: a player who walks into aggro range gets attacked on
    /// sight — the monster aggros and swings first
    #[test]
    fn monster_initiates_attack_in_aggro_range() {
        let (mut sim, pid) = rider_sim();
        let (lx, ly) = open_lane(&sim).expect("an open lane somewhere");
        {
            let p = sim.player_mut(pid).unwrap();
            p.x = lx;
            p.y = ly;
            p.def = 0.0;
            p.dodge = 0.0;
        }
        let mid = sim.spawn_monster(0, "slime", lx + 3.0, ly, 0.0); // aggro 5 > 3.0
        for _ in 0..120 {
            sim.step();
        }
        assert_eq!(sim.monster(mid).unwrap().target, pid, "the monster must aggro on sight");
        assert!(
            sim.player(pid).unwrap().hp < sim.player(pid).unwrap().maxhp,
            "the aggroed monster must attack first"
        );
    }

    /// an AI player that gets hit fights its attacker back — and the red-bar
    /// state rides p.target
    #[test]
    fn attacked_bot_fights_its_attacker_back() {
        let (mut sim, pid) = rider_sim();
        let (lx, ly) = open_lane(&sim).expect("an open lane somewhere");
        {
            let p = sim.player_mut(pid).unwrap();
            p.x = lx;
            p.y = ly;
            p.def = 0.0;
            p.dodge = 0.0;
        }
        let bid = sim.spawn_player("foebot".into(), 0, 1, 0, None);
        let brain = crate::sim_bot::BotBrain::new(0, &mut sim.rng);
        {
            let p = sim.player_mut(bid).unwrap();
            p.x = lx + 1.5;
            p.y = ly;
            p.def = 0.0;
            p.dodge = 0.0;
            p.bot = Some(brain);
        }
        // the player swings at the bot
        let mut op = sim.player(pid).cloned().unwrap();
        sim.hit_player(&mut op, bid, 1.0);
        assert_eq!(sim.player(bid).unwrap().bot.as_ref().unwrap().foe_pid, pid, "the bot must remember its attacker");
        // it answers back within a second
        for _ in 0..30 {
            sim.step();
        }
        assert!(
            sim.player(pid).unwrap().hp < sim.player(pid).unwrap().maxhp,
            "the bot must attack its attacker back"
        );
        // the red-bar mirror: the fight-foe rides p.target
        assert_eq!(sim.player(bid).unwrap().target, pid);
    }

    /// a monster that bites a bot puts itself on the bot's hunt list — the bot
    /// answers the bite (a level-9 wolf outruns the bot's hunt filter, so the
    /// bite is the only thing that can put it on the list)
    #[test]
    fn bot_fights_back_the_monster_that_hit_it() {
        let (mut sim, pid) = rider_sim();
        let (lx, ly) = open_lane(&sim).expect("an open lane somewhere");
        {
            let p = sim.player_mut(pid).unwrap();
            p.x = lx;
            p.y = ly;
            p.def = 0.0;
            p.dodge = 0.0;
        }
        let bid = sim.spawn_player("bitebot".into(), 0, 1, 0, None);
        let brain = crate::sim_bot::BotBrain::new(0, &mut sim.rng);
        {
            let p = sim.player_mut(bid).unwrap();
            p.x = lx + 1.5;
            p.y = ly;
            p.def = 0.0;
            p.dodge = 0.0;
            p.bot = Some(brain);
        }
        // the wolf spawns next to the bot: the bot (1.0 away) is closer than
        // the real player (1.5 away), so the wolf bites the bot
        let mid = sim.spawn_monster(0, "wolf", lx + 2.5, ly, 0.0);
        for _ in 0..60 {
            sim.step();
        }
        let br = sim.player(bid).unwrap().bot.as_ref().unwrap();
        assert_eq!(br.target, mid, "the bot must answer the monster that bit it");
        assert_eq!(br.foe_pid, 0, "a monster bite is not a player fight-foe");
    }

    /// the fight-foe drops when it outruns the leash: the bot goes back to
    /// business and the bar returns to blue (p.target = 0)
    #[test]
    fn bot_drops_a_foe_that_outruns_the_leash() {
        let (mut sim, pid) = rider_sim();
        let (lx, ly) = open_lane(&sim).expect("an open lane somewhere");
        let bid = sim.spawn_player("leashbot".into(), 0, 1, 0, None);
        let brain = crate::sim_bot::BotBrain::new(0, &mut sim.rng);
        {
            let p = sim.player_mut(bid).unwrap();
            p.x = lx;
            p.y = ly;
            p.bot = Some(brain);
            p.bot.as_mut().unwrap().foe_pid = pid;
        }
        // the foe stands 20 tiles away — past the leash
        {
            let p = sim.player_mut(pid).unwrap();
            p.x = lx + 20.0;
            p.y = ly;
        }
        for _ in 0..5 {
            sim.step();
        }
        let br = sim.player(bid).unwrap().bot.as_ref().unwrap();
        assert_eq!(br.foe_pid, 0, "a foe past the leash must drop");
        assert_eq!(sim.player(bid).unwrap().target, 0, "the bar mirror must clear");
    }

    /// a ranged player's shot hits an AI player standing in the way — and the
    /// bot answers the shot
    #[test]
    fn ranged_shot_hits_a_player_and_the_bot_answers() {
        let (mut sim, aid) = rider_sim();
        let (lx, ly) = open_lane(&sim).expect("an open lane somewhere");
        {
            let p = sim.player_mut(aid).unwrap();
            p.x = lx;
            p.y = ly;
            p.def = 0.0;
            p.dodge = 0.0;
            p.cls = 1; // mage: ranged basic attack
        }
        let bid = sim.spawn_player("shotbot".into(), 0, 1, 0, None);
        let brain = crate::sim_bot::BotBrain::new(0, &mut sim.rng);
        {
            let p = sim.player_mut(bid).unwrap();
            p.x = lx + 4.0;
            p.y = ly;
            p.def = 0.0;
            p.dodge = 0.0;
            p.bot = Some(brain);
        }
        // the mage shoots at the bot
        let mut op = sim.player(aid).cloned().unwrap();
        sim.do_attack(&mut op, bid);
        assert_eq!(sim.projs.len(), 1, "the shot must fly");
        for _ in 0..30 {
            sim.step();
        }
        let br = sim.player(bid).unwrap().bot.as_ref().unwrap();
        assert_eq!(br.foe_pid, aid, "the bot must answer the shot");
        assert!(sim.player(bid).unwrap().hp < sim.player(bid).unwrap().maxhp, "the shot must land");
    }

    // ---- party + loot rolls --------------------------------------------------

    /// two characters in the same zone, 2 tiles apart (invite distance ok)
    fn party_sim() -> (WorldSim, u32, u32) {
        let mut sim = WorldSim::new(4242, "party");
        let a = sim.spawn_player("anker".into(), 0, 1, 0, None);
        let b = sim.spawn_player("bracket".into(), 0, 1, 0, None);
        let (zone, ax, ay) = {
            let pa = sim.player(a).unwrap();
            (pa.zone, pa.x, pa.y)
        };
        {
            let pb = sim.player_mut(b).unwrap();
            pb.zone = zone;
            pb.x = ax + 2.0;
            pb.y = ay;
        }
        (sim, a, b)
    }

    #[test]
    fn party_invite_lands_on_the_anchor_and_accept_folds_the_invitee_in() {
        let (mut sim, a, b) = party_sim();
        let idx_b = sim.players.iter().position(|p| p.id == b).unwrap();
        sim.do_party_invite(0, b); // the inviter (index 0) offers b a spot
        assert_eq!(sim.player(a).unwrap().invites, vec![b]);
        assert_eq!(sim.player(b).unwrap().party, 0);
        assert!(sim.party_ver > 0);
        // the invitee answers: b joins a's party (solo anchor: a's own pid)
        sim.do_party_inv_res(idx_b, a, 1);
        assert_eq!(sim.player(b).unwrap().party, a);
        assert_eq!(sim.player(a).unwrap().party, a);
        assert!(sim.player(a).unwrap().invites.is_empty(), "the answer cleared the invite");
    }

    #[test]
    fn party_request_flow_accept_and_decline() {
        let (mut sim, a, b) = party_sim();
        let idx_b = sim.players.iter().position(|p| p.id == b).unwrap();
        // b asks a for an invite (a is solo -> the request lands on a's list)
        sim.do_party_req(idx_b, a);
        assert_eq!(sim.player(a).unwrap().reqs, vec![b]);
        // a declines: the request drops, nobody joins
        sim.do_party_res(0, b, 0);
        assert!(sim.player(a).unwrap().reqs.is_empty());
        assert_eq!(sim.player(b).unwrap().party, 0);
        // b asks again, a accepts: b joins a's party
        sim.do_party_req(idx_b, a);
        sim.do_party_res(0, b, 1);
        assert_eq!(sim.player(b).unwrap().party, a);
        assert_eq!(sim.player(a).unwrap().party, a);
    }

    /// distance doesn't matter for party invites — the map does: a target far
    /// away in the same zone still gets the invite, a target in another zone
    /// is refused
    #[test]
    fn party_invite_ignores_distance_but_needs_the_same_map() {
        let (mut sim, a, b) = party_sim();
        // same zone, across the map: the invite still lands
        {
            let pb = sim.player_mut(b).unwrap();
            pb.x += 400.0;
        }
        sim.do_party_invite(0, b);
        assert_eq!(sim.player(a).unwrap().invites, vec![b], "the far-away invite lands");
        // a different zone: refused, nobody is invited
        let (mut sim2, a2, b2) = party_sim();
        {
            let pb = sim2.player_mut(b2).unwrap();
            pb.zone += 1;
        }
        sim2.do_party_invite(0, b2);
        assert!(
            sim2.player(a2).unwrap().invites.is_empty(),
            "the other-zone invite never lands"
        );
    }

    #[test]
    fn loot_roll_need_beats_greed_and_resolves_early() {
        let (mut sim, a, b) = party_sim();
        let idx_b = sim.players.iter().position(|p| p.id == b).unwrap();
        sim.player_mut(a).unwrap().party = a;
        sim.player_mut(b).unwrap().party = a;
        let (zone, ax, ay) = {
            let pa = sim.player(a).unwrap();
            (pa.zone, pa.x, pa.y)
        };
        sim.loot_rolls.push(LootRoll {
            id: 1, party: a, zone, x: ax, y: ay,
            item: item("wood"), deadline: sim.t + LOOT_ROLL_DUR, rolls: Vec::new(),
        });
        // a rolls GREED; not everyone has rolled yet
        sim.do_loot_roll(0, 1, 1);
        assert_eq!(sim.loot_rolls.len(), 1, "one member left to roll");
        // b rolls NEED -> every member rolled -> early resolve. The rule
        // priority decides, not d100: NEED beats GREED whatever was rolled.
        sim.do_loot_roll(idx_b, 1, 0);
        assert!(sim.loot_rolls.is_empty(), "every member rolled -> resolved");
        assert_eq!(sim.ground.len(), 0, "the winner's inventory took the item");
        let inv = &sim.player(b).unwrap().inv;
        assert!(inv.iter().any(|i| i.key == "wood"), "the NEED winner holds the item: {:?}", inv);
    }

    #[test]
    fn loot_roll_nobody_rolling_leaves_a_ground_pile() {
        let (mut sim, a, b) = party_sim();
        let idx_b = sim.players.iter().position(|p| p.id == b).unwrap();
        sim.player_mut(a).unwrap().party = a;
        sim.player_mut(b).unwrap().party = a;
        let (zone, ax, ay) = {
            let pa = sim.player(a).unwrap();
            (pa.zone, pa.x, pa.y)
        };
        sim.loot_rolls.push(LootRoll {
            id: 1, party: a, zone, x: ax, y: ay,
            item: item("wood"), deadline: sim.t + LOOT_ROLL_DUR, rolls: Vec::new(),
        });
        sim.do_loot_roll(0, 1, 3); // a: PASS
        sim.do_loot_roll(idx_b, 1, 3); // b: PASS -> resolved, nobody wins
        assert!(sim.loot_rolls.is_empty());
        assert_eq!(sim.ground.len(), 1, "the item stays on the ground");
        assert_eq!(sim.ground[0].item.key, "wood");
    }

    #[test]
    fn loot_roll_deadline_resolves_without_everyone() {
        let (mut sim, a, b) = party_sim();
        sim.player_mut(a).unwrap().party = a;
        sim.player_mut(b).unwrap().party = a;
        let (zone, ax, ay) = {
            let pa = sim.player(a).unwrap();
            (pa.zone, pa.x, pa.y)
        };
        sim.loot_rolls.push(LootRoll {
            id: 1, party: a, zone, x: ax, y: ay,
            item: item("wood"), deadline: sim.t - 1.0, rolls: Vec::new(),
        });
        // only a rolls; b never does — the deadline must still resolve it
        sim.do_loot_roll(0, 1, 0);
        assert_eq!(sim.loot_rolls.len(), 1, "b has not rolled, no early resolve");
        sim.step_loot_rolls();
        assert!(sim.loot_rolls.is_empty(), "the deadline resolved the roll");
        let inv = &sim.player(a).unwrap().inv;
        assert!(inv.iter().any(|i| i.key == "wood"), "the only roller won: {:?}", inv);
    }

    // ---- friendly fire ---------------------------------------------------------

    /// a melee swing at a party-mate whiffs: the target resolves to nothing —
    /// no damage, no cooldown burned. Control: the same swing lands once the
    /// mate steps out of the party
    #[test]
    fn melee_party_mates_do_not_hit_each_other() {
        let (mut sim, a, b) = party_sim();
        sim.player_mut(a).unwrap().party = a;
        sim.player_mut(b).unwrap().party = a;
        {
            let pb = sim.player_mut(b).unwrap();
            pb.def = 0.0;
            pb.dodge = 0.0;
        }
        let hp0 = sim.player(b).unwrap().hp;
        // a swings at b — 2 tiles apart, inside melee range (rge 1.9 + 0.8)
        let mut op = sim.player(a).cloned().unwrap();
        sim.do_attack(&mut op, b);
        assert_eq!(sim.player(b).unwrap().hp, hp0, "a party-mate swing must not land");
        assert_eq!(sim.player(a).unwrap().atk_cd, 0.0, "the whiff must not burn the cooldown");
        // control: b steps out of the party — the same swing lands
        sim.player_mut(b).unwrap().party = 0;
        let mut op = sim.player(a).cloned().unwrap();
        sim.do_attack(&mut op, b);
        assert!(sim.player(b).unwrap().hp < hp0, "an un-partyed mate still takes the swing");
    }

    /// a ranged shot aimed at a party-mate never leaves the hand: the target
    /// resolves to nothing — no bolt flies, no cooldown burns
    #[test]
    fn ranged_shot_at_a_party_mate_never_leaves_the_hand() {
        let (mut sim, a, b) = party_sim();
        sim.player_mut(a).unwrap().party = a;
        sim.player_mut(b).unwrap().party = a;
        sim.player_mut(a).unwrap().cls = 1; // mage: ranged basic attack
        let hp0 = sim.player(b).unwrap().hp;
        let mut op = sim.player(a).cloned().unwrap();
        sim.do_attack(&mut op, b);
        assert!(sim.projs.is_empty(), "no bolt at a party-mate: {} bolts in flight", sim.projs.len());
        assert_eq!(sim.player(b).unwrap().hp, hp0, "the shot must not land");
        assert_eq!(sim.player(a).unwrap().atk_cd, 0.0, "the whiff must not burn the cooldown");
    }

    /// a bolt flying down the line passes through a party wall: the shooter's
    /// bolt skips the party-mate standing in the way and lands on the
    /// un-partyed player behind them
    #[test]
    fn a_bolt_passes_through_a_party_wall() {
        let (mut sim, a, b) = party_sim();
        let (lx, ly) = open_lane(&sim).expect("an open lane somewhere");
        let c = sim.spawn_player("stranger".into(), 0, 1, 0, None);
        let zone = sim.player(a).unwrap().zone;
        {
            let pa = sim.player_mut(a).unwrap();
            pa.x = lx;
            pa.y = ly;
            pa.party = a;
        }
        {
            let pb = sim.player_mut(b).unwrap();
            pb.x = lx + 2.0;
            pb.y = ly;
            pb.party = a;
            pb.def = 0.0;
            pb.dodge = 0.0;
        }
        {
            let pc = sim.player_mut(c).unwrap();
            pc.zone = zone;
            pc.x = lx + 4.0;
            pc.y = ly;
            pc.def = 0.0;
            pc.dodge = 0.0;
        }
        let (hp_b0, hp_c0) = (sim.player(b).unwrap().hp, sim.player(c).unwrap().hp);
        // a bolt from a flying down the lane, straight at c
        sim.projs.push(Proj {
            x: lx,
            y: ly,
            vx: 11.0,
            vy: 0.0,
            owner: a,
            is_monster: false,
            atk: 12.0,
            mult: 1.0,
            crit: 0.0,
            aoe: 0.0,
            kind: 0,
            life: 0.85,
            zone,
        });
        for _ in 0..30 {
            sim.step();
        }
        assert_eq!(sim.player(b).unwrap().hp, hp_b0, "the bolt must pass through the party-mate");
        assert!(sim.player(c).unwrap().hp < hp_c0, "the bolt must land on the stranger behind");
    }
}
