//! ============================================================================
//! LUMENFORGE ENGINE — lf-rpg
//! RPG domain: items, stats, XP, combat (+combos), enchant (KO glow),
//! crafting, buildings, trading / auction / merchant rules, quests.
//! Pure logic + data — used identically by the authoritative server and
//! (for display) by the clients. Zero dependencies beyond lf-core/lf-world.
//! ============================================================================
pub mod content;
pub use content::*;

use lf_core::Rng;

// ---------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Weapon,
    Armor,
    Trinket,
    Potion,
    Material,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    Weapon,
    Armor,
    Trinket,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub key: String,
    pub name: String,
    pub kind: ItemKind,
    pub slot: Option<Slot>,
    pub rarity: u32, // 0 common 1 magic 2 rare 3 epic 4 legendary
    pub count: u32,
    pub atk: f32,
    pub def: f32,
    pub hp: f32,
    pub mp: f32,
    pub spd: f32,
    pub crit: f32,
    pub dodge: f32,
    pub heal: f32, // potion: fraction of max hp
    pub mana: f32, // potion: fraction of max mp
    pub enchant: u32,
    pub val: u32,
}

pub fn item(key: &str) -> Item {
    let d = content::item_def(key);
    Item {
        key: key.to_string(),
        name: d.name.to_string(),
        kind: d.kind,
        slot: d.slot,
        rarity: 0,
        count: 1,
        atk: d.atk,
        def: d.def,
        hp: d.hp,
        mp: d.mp,
        spd: 0.0,
        crit: d.crit,
        dodge: d.dodge,
        heal: d.heal,
        mana: d.mana,
        enchant: 0,
        val: d.val,
    }
}

/// roll rarity weights by tier (higher tiers skew better)
pub fn roll_rarity(tier: u32, rng: &mut Rng) -> u32 {
    let r = rng.f32();
    let shift = (tier.saturating_sub(1)) as f32 * 0.04;
    let c = 0.58 + shift;
    let m = 0.24;
    let ra = 0.11;
    let e = 0.045;
    let t = c + m + ra + e;
    if r < c {
        0
    } else if r < c + m {
        1
    } else if r < c + m + ra {
        2
    } else if r < t {
        3
    } else {
        4
    }
}

/// generate a rolled item from a base key at given tier/rarity
pub fn rolled_item(key: &str, tier: u32, rarity: u32, rng: &mut Rng) -> Item {
    let mut it = item(key);
    it.rarity = rarity;
    let rar_m = 1.0 + rarity as f32 * 0.22;
    let tier_m = 1.0 + (tier as f32 - 1.0) * 0.35;
    let m = rar_m * tier_m;
    let mut bonus = 0.0f32;
    if it.atk > 0.0 {
        it.atk *= m;
        bonus = it.atk;
    }
    if it.def > 0.0 {
        it.def *= m;
        bonus = it.def;
    }
    if it.hp > 0.0 {
        it.hp *= m;
        bonus = it.hp;
    }
    if it.mp > 0.0 {
        it.mp *= m;
        bonus = it.mp;
    }
    // magic+ items get a secondary affix
    if rarity >= 1 && rng.chance(0.7) {
        let aff = rng.range(0, 4) as u32;
        let amt = (2.0 + tier as f32 * 1.5) * (1.0 + rarity as f32 * 0.4);
        match aff {
            0 => it.crit += amt,
            1 => it.dodge += amt,
            2 => it.hp += amt * 6.0,
            _ => it.mp += amt * 5.0,
        }
    }
    // legendary weapon/armor: small all-rounder
    if rarity == 4 && it.kind == ItemKind::Weapon {
        it.hp += 20.0 * tier as f32;
        it.mp += 15.0 * tier as f32;
    }
    it.val = ((bonus * 4.0 + (it.atk + it.def + it.hp * 0.3 + it.mp * 0.3) * 2.0) * (1.0 + rarity as f32 * 0.9) + 4.0).round() as u32;
    // procedural name for magic+
    if rarity >= 1 {
        let pre: &'static str = match (rarity, rng.range(0, 4) as u32) {
            (1, 0) => "Fine",
            (1, 1) => "Sturdy",
            (1, 2) => "Keen",
            (1, _) => "Polished",
            (2, 0) => "Gleaming",
            (2, 1) => "Warded",
            (2, 2) => "Fury's",
            (2, _) => "Stormbound",
            (3, 0) => "Dragonforged",
            (3, 1) => "Soulrender",
            (3, _) => "Eclipse",
            (4, 0) => "Godslayer's",
            (4, 1) => "Aetherborn",
            _ => "Mythic",
        };
        let suf: &'static str = match (rarity, rng.range(0, 4) as u32) {
            (1, 0) => "",
            (1, _) => " of Might",
            (2, 0) => " of the Vale",
            (2, 1) => " of Embers",
            (2, _) => " of the Hunt",
            (3, 0) => " of Ruin",
            (3, 1) => " of the Deep",
            (3, _) => " of Shadows",
            (4, 0) => " of Aetheria",
            (4, 1) => " of the Dawn",
            _ => " of Eternity",
        };
        it.name = format!("{} {}{}", pre, it.name, suf);
    }
    it
}

pub fn stack(inv: &mut Vec<Item>, it: &mut Item) {
    if it.kind == ItemKind::Material || it.kind == ItemKind::Potion {
        if let Some(s) = inv.iter_mut().find(|s| s.key == it.key && s.enchant == it.enchant && s.count < 99) {
            let take = (it.count).min(99 - s.count);
            s.count += take;
            it.count -= take;
            if it.count > 0 {
                let mut c = it.clone();
                c.count = it.count;
                inv.push(c);
            }
            return;
        }
    }
    inv.push(it.clone());
}
pub const INV_SIZE: usize = 20;

// ---------------------------------------------------------------------------
// Stats / XP
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub maxhp: f32,
    pub maxmp: f32,
    pub atk: f32,
    pub def: f32,
    pub spd: f32,
    pub rge: f32,
    pub crit: f32,
    pub dodge: f32,
}

pub fn base_stats(cls: u32) -> Stats {
    match cls {
        0 => Stats { maxhp: 110.0, maxmp: 40.0, atk: 11.0, def: 9.0, spd: 3.4, rge: 1.9, crit: 5.0, dodge: 4.0 },   // knight
        1 => Stats { maxhp: 80.0, maxmp: 120.0, atk: 13.0, def: 4.0, spd: 3.3, rge: 7.0, crit: 6.0, dodge: 4.0 },  // mage (staff bolts)
        2 => Stats { maxhp: 90.0, maxmp: 60.0, atk: 12.0, def: 6.0, spd: 3.8, rge: 2.0, crit: 18.0, dodge: 10.0 }, // rogue
        3 => Stats { maxhp: 95.0, maxmp: 70.0, atk: 12.5, def: 5.0, spd: 3.5, rge: 8.0, crit: 10.0, dodge: 6.0 },  // archer
        _ => Stats::default(),
    }
}
pub fn level_stats(level: u32) -> Stats {
    Stats {
        maxhp: 110.0 + (level - 1) as f32 * 14.0,
        maxmp: 50.0 + (level - 1) as f32 * 8.0,
        atk: 8.0 + (level - 1) as f32 * 1.6,
        def: 4.0 + (level - 1) as f32 * 1.1,
        spd: 3.4,
        rge: 1.9,
        crit: 4.0,
        dodge: 4.0,
    }
}
pub fn equip_stats(inv: &[Item], eq: &[Option<Item>]) -> Stats {
    let mut s = Stats::default();
    let add = |s: &mut Stats, it: &Item| {
        let em = 1.0 + it.enchant as f32 * 0.04; // enchant: +4% per level to primary
        s.atk += it.atk * if it.slot == Some(Slot::Weapon) { em } else { 1.0 };
        s.def += it.def * if it.slot == Some(Slot::Armor) { em } else { 1.0 };
        s.maxhp += it.hp * if it.slot == Some(Slot::Armor) { em } else { 1.0 };
        s.maxmp += it.mp;
        s.spd += it.spd;
        s.crit += it.crit;
        s.dodge += it.dodge;
    };
    for it in eq.iter().flatten() {
        add(&mut s, it);
    }
    let _ = inv; // trinkets counted via eq
    s
}
pub fn player_stats(cls: u32, level: u32, eq: &[Option<Item>]) -> Stats {
    let mut s = base_stats(cls);
    let lv = level_stats(level);
    s.maxhp = lv.maxhp;
    s.maxmp = lv.maxmp + s.maxmp * 0.3;
    s.atk = lv.atk + s.atk * 0.4;
    s.def = lv.def + s.def * 0.5;
    s.spd = s.spd;
    let es = equip_stats(&[], eq);
    s.maxhp += es.maxhp;
    s.maxmp += es.maxmp;
    s.atk += es.atk;
    s.def += es.def;
    s.spd += es.spd;
    s.crit += es.crit;
    s.dodge += es.dodge;
    s
}

pub fn xp_to_next(level: u32) -> u32 {
    ((20.0 * (level as f32).powf(1.8)).round() as u32).max(20)
}

// ---------------------------------------------------------------------------
// Combat
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, Default)]
pub struct DmgResult {
    pub dmg: f32,
    pub crit: bool,
    pub dodged: bool,
}

pub fn calc_damage(atk: f32, def: f32, mult: f32, crit: f32, dodge: f32, rng: &mut Rng) -> DmgResult {
    if dodge > 0.0 && rng.f32() * 100.0 < dodge {
        return DmgResult { dmg: 0.0, crit: false, dodged: true };
    }
    let is_crit = rng.f32() * 100.0 < crit;
    let base = atk * mult - def * 0.55;
    let var = 0.9 + rng.f32() * 0.2;
    let critm = if is_crit { 1.6 } else { 1.0 };
    DmgResult { dmg: (base * var * critm).max(1.0), crit: is_crit, dodged: false }
}

/// basic-attack combo chain (3 hits) — the 4th input restarts or uses ability
pub struct ComboDef {
    pub mult: f32,
    pub knock: f32,
    pub stun: f32,
    pub name: &'static str,
}
pub const COMBOS: [ComboDef; 3] = [
    ComboDef { mult: 1.0, knock: 0.25, stun: 0.0, name: "Jab" },
    ComboDef { mult: 1.15, knock: 0.35, stun: 0.0, name: "Cross" },
    ComboDef { mult: 1.6, knock: 1.3, stun: 0.35, name: "Finisher" },
];
pub const COMBO_WINDOW: f32 = 1.0; // seconds to continue the chain

// ---------------------------------------------------------------------------
// Abilities
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AbTy {
    MeleeArc,
    Proj,
    Aoe,
    AoePoint,
    Buff,
    Heal,
    Blink,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct AbExtra {
    pub arc: f32,
    pub knock: f32,
    pub stun: f32,
    pub proj_speed: f32,
    pub aoe_r: f32,
    pub slow_t: f32,
    pub slow_pct: f32,
    pub buff_dur: f32,
    pub buff_atk: f32,
    pub buff_def: f32,
    pub buff_crit: f32,
    pub buff_dodge: f32,
    pub heal_pct: f32,
    pub dash: f32,
    pub poison_t: f32,
    pub poison_dps: f32,
    pub proj_aoe: f32,
}
#[derive(Clone, Copy, Debug)]
pub struct AbilityDef {
    pub name: &'static str,
    pub ty: AbTy,
    pub cd: f32,
    pub mp: f32,
    pub mult: f32,
    pub range: f32,
    pub extra: AbExtra,
    pub fx: &'static str,
}

// class ability tables: [class] -> 3 abilities
pub fn abilities(cls: u32) -> [AbilityDef; 3] {
    match cls {
        0 => [
            AbilityDef {
                name: "Cleave", ty: AbTy::MeleeArc, cd: 4.0, mp: 10.0, mult: 1.5, range: 2.2, fx: "slash",
                extra: AbExtra { arc: std::f32::consts::PI, knock: 1.0, ..Default::default() },
            },
            AbilityDef {
                name: "Shield Bash", ty: AbTy::MeleeArc, cd: 7.0, mp: 16.0, mult: 1.3, range: 2.0, fx: "bash",
                extra: AbExtra { arc: std::f32::consts::PI, knock: 2.0, stun: 1.1, ..Default::default() },
            },
            AbilityDef {
                name: "War Cry", ty: AbTy::Buff, cd: 14.0, mp: 22.0, mult: 0.0, range: 0.0, fx: "cry",
                extra: AbExtra { buff_dur: 6.0, buff_atk: 0.25, buff_def: 0.35, ..Default::default() },
            },
        ],
        1 => [
            AbilityDef {
                name: "Firebolt", ty: AbTy::Proj, cd: 2.2, mp: 10.0, mult: 1.7, range: 9.0, fx: "fire",
                extra: AbExtra { proj_speed: 11.0, proj_aoe: 1.4, ..Default::default() },
            },
            AbilityDef {
                name: "Frost Nova", ty: AbTy::Aoe, cd: 10.0, mp: 24.0, mult: 1.2, range: 3.6, fx: "ice",
                extra: AbExtra { aoe_r: 3.6, slow_t: 3.0, slow_pct: 0.45, ..Default::default() },
            },
            AbilityDef {
                name: "Blink", ty: AbTy::Blink, cd: 8.0, mp: 14.0, mult: 0.0, range: 0.0, fx: "blink",
                extra: AbExtra { dash: 4.5, buff_dodge: 30.0, buff_dur: 1.2, ..Default::default() },
            },
        ],
        2 => [
            AbilityDef {
                name: "Backstab", ty: AbTy::MeleeArc, cd: 5.0, mp: 12.0, mult: 2.3, range: 2.0, fx: "stab",
                extra: AbExtra { arc: std::f32::consts::PI, knock: 0.6, ..Default::default() },
            },
            AbilityDef {
                name: "Smoke Veil", ty: AbTy::Buff, cd: 12.0, mp: 16.0, mult: 0.0, range: 0.0, fx: "smoke",
                extra: AbExtra { buff_dur: 5.0, buff_dodge: 45.0, ..Default::default() },
            },
            AbilityDef {
                name: "Venom Edge", ty: AbTy::Buff, cd: 14.0, mp: 18.0, mult: 0.0, range: 0.0, fx: "poison",
                extra: AbExtra { buff_dur: 6.0, buff_atk: 0.1, poison_t: 4.0, poison_dps: 6.0, ..Default::default() },
            },
        ],
        _ => [
            AbilityDef {
                name: "Power Shot", ty: AbTy::Proj, cd: 3.0, mp: 10.0, mult: 1.9, range: 10.0, fx: "arrow",
                extra: AbExtra { proj_speed: 13.0, ..Default::default() },
            },
            AbilityDef {
                name: "Arrow Storm", ty: AbTy::AoePoint, cd: 11.0, mp: 24.0, mult: 1.3, range: 9.0, fx: "arrowstorm",
                extra: AbExtra { aoe_r: 2.8, ..Default::default() },
            },
            AbilityDef {
                name: "Eagle Eye", ty: AbTy::Buff, cd: 13.0, mp: 16.0, mult: 0.0, range: 0.0, fx: "focus",
                extra: AbExtra { buff_dur: 6.0, buff_atk: 0.2, buff_crit: 35.0, ..Default::default() },
            },
        ],
    }
}

// ---------------------------------------------------------------------------
// Monsters & bosses
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SpecialKind {
    None,
    Enrage,       // +50% atk below 35% hp
    Bolt,         // ranged bolt
    Charge,       // lunge
    Summon,       // summon 2 of `summon_key` at 50% hp
    Drain,        // heal on hit
    Breath,       // cone aoe every 6s
    Slam,         // ring aoe every 7s
    EnrageSummon, // enrage + summon at 35%
}

#[derive(Clone, Debug)]
pub struct Drop {
    pub key: &'static str,
    pub chance: f32,
    pub cnt: (u32, u32),
}

#[derive(Clone, Debug)]
pub struct MonsterDef {
    pub key: &'static str,
    pub name: &'static str,
    pub tier: u32,
    pub hp: f32,
    pub atk: f32,
    pub def: f32,
    pub spd: f32,
    pub rge: f32,
    pub aggro: f32,
    pub xp: u32,
    pub gold: (u32, u32),
    pub size: f32,
    pub ranged: bool,
    pub special: SpecialKind,
    pub summon_key: &'static str,
    pub boss: bool,
    /// enemy NPC: a humanoid hostile (red bar, name label, gear inventory in
    /// `drops`, humanoid sprite) instead of a blob monster
    pub humanoid: bool,
    pub drops: &'static [Drop],
}

pub fn monster(key: &str) -> Option<&'static MonsterDef> {
    content::MONSTERS.iter().find(|m| m.key == key)
}

// per-level scaling for dungeon depth: stats * (1 + 0.18*(depth))
pub fn monster_scaled(m: &MonsterDef, depth: f32) -> (f32, f32, f32) {
    let s = 1.0 + depth * 0.18;
    (m.hp * s, m.atk * s, m.def * s)
}

// ---------------------------------------------------------------------------
// Enchant (Knight-Online style)
// ---------------------------------------------------------------------------
pub const ENCHANT_MAX: u32 = 10;

/// success chance to reach NEXT level `to_lv` (1..=10)
pub fn enchant_chance(to_lv: u32) -> f32 {
    match to_lv {
        1 => 0.90,
        2 => 0.82,
        3 => 0.74,
        4 => 0.65,
        5 => 0.55,
        6 => 0.45,
        7 => 0.34,
        8 => 0.24,
        9 => 0.14,
        10 => 0.06,
        _ => 0.01,
    }
}
pub fn enchant_gold(to_lv: u32) -> u32 {
    (30.0 * to_lv as f32 * to_lv as f32 * 0.6).round() as u32
}
pub fn enchant_crystals(to_lv: u32) -> u32 {
    match to_lv {
        1..=4 => 1,
        5..=7 => 2,
        _ => 3,
    }
}
/// failure: +5 and above destroys the item; lower drops one level
pub fn enchant_fail(to_lv: u32) -> &'static str {
    if to_lv >= 5 { "destroyed" } else { "downgraded" }
}

// ---------------------------------------------------------------------------
// Crafting
// ---------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct Recipe {
    pub key: &'static str,
    pub out: &'static str,
    pub out_count: u32,
    pub mat: &'static [(&'static str, u32)],
    pub min_level: u32,
}

pub fn can_craft(inv: &[Item], r: &Recipe, level: u32) -> bool {
    if level < r.min_level {
        return false;
    }
    r.mat.iter().all(|(k, n)| inv.iter().filter(|i| i.key == *k).map(|i| i.count).sum::<u32>() >= *n)
}
pub fn apply_craft(inv: &mut Vec<Item>, r: &Recipe) -> Option<Item> {
    if !can_craft(inv, r, 999) {
        return None;
    }
    for (k, n) in r.mat {
        let mut need = *n;
        let mut i = 0;
        while i < inv.len() && need > 0 {
            if inv[i].key == *k {
                let take = need.min(inv[i].count);
                inv[i].count -= take;
                need -= take;
                if inv[i].count == 0 {
                    inv.swap_remove(i);
                } else {
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
    }
    let mut out = item(r.out);
    out.count = r.out_count;
    Some(out)
}

// ---------------------------------------------------------------------------
// Buildings
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BuildKind {
    Campfire,
    Torch,
    Barricade,
    Flag,
    Chest,
    Stall,
}
#[derive(Clone, Debug)]
pub struct BuildDef {
    pub kind: BuildKind,
    pub name: &'static str,
    pub cost: &'static [(&'static str, u32)],
    pub hp: f32,
    pub ttl: f32, // seconds, 0 = permanent
    pub solid: bool,
    pub range: f32, // interaction/heal radius
}
pub const BUILDS: [BuildDef; 6] = [
    BuildDef { kind: BuildKind::Campfire, name: "Campfire", cost: &[("wood", 2)], hp: 0.0, ttl: 480.0, solid: false, range: 3.0 },
    BuildDef { kind: BuildKind::Torch, name: "Torch", cost: &[("wood", 1), ("cloth", 1)], hp: 0.0, ttl: 900.0, solid: false, range: 4.0 },
    BuildDef { kind: BuildKind::Barricade, name: "Barricade", cost: &[("wood", 3), ("stone", 2)], hp: 260.0, ttl: 0.0, solid: true, range: 0.0 },
    BuildDef { kind: BuildKind::Flag, name: "Flag", cost: &[("cloth", 2), ("wood", 1)], hp: 0.0, ttl: 1800.0, solid: false, range: 0.0 },
    BuildDef { kind: BuildKind::Chest, name: "Storage Chest", cost: &[("wood", 4), ("stone", 3)], hp: 0.0, ttl: 0.0, solid: false, range: 1.6 },
    BuildDef { kind: BuildKind::Stall, name: "Merchant Stall", cost: &[("wood", 3), ("stone", 2), ("cloth", 2)], hp: 0.0, ttl: 0.0, solid: false, range: 2.2 },
];

// ---------------------------------------------------------------------------
// Trading / Auction / Merchant rules
// ---------------------------------------------------------------------------
pub const TRADE_RANGE: f32 = 6.0;
pub const TRADE_SLOTS: usize = 4;
pub const MERCHANT_MAX_LISTINGS: usize = 8;
pub const AH_FEE_PCT: f32 = 0.05;
pub const AH_MIN_FEE: u32 = 5;
pub const AH_DURATION: f32 = 600.0; // 10 min
pub const AH_BOX: usize = 8;

/// auction bid increment: max(2g, 10% of current)
pub fn bid_increment(cur: u32) -> u32 {
    (cur as f32 * 0.10f32 + 2.0f32).round() as u32
}
pub fn ah_fee(price: u32) -> u32 {
    (price as f32 * AH_FEE_PCT).round().max(AH_MIN_FEE as f32) as u32
}
/// player-shop: default sell price for an item (100% of value), buy price (50%)
pub fn shop_prices(it: &Item) -> (u32, u32) {
    let v = it.val.max(1);
    (v, (v as f32 * 0.5).round() as u32)
}

// ---------------------------------------------------------------------------
// Quests
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum QuestTy {
    Kill,
    Reach,
    Boss,
    Talk,
}
#[derive(Clone, Debug)]
pub struct QuestDef {
    pub key: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub giver: &'static str,
    pub ty: QuestTy,
    pub target: &'static str,
    pub count: u32,
    pub xp: u32,
    pub gold: u32,
    pub item: Option<&'static str>,
    pub next: Option<&'static str>,
    pub repeatable: bool,
}
#[derive(Clone, Debug, Default)]
pub struct QuestState {
    pub status: u8, // 0 locked, 1 active, 2 ready, 3 done
    pub count: u32,
}

// ---------------------------------------------------------------------------
// Chat commands / misc
// ---------------------------------------------------------------------------
pub fn xp_for_kill(m: &MonsterDef, depth: f32) -> u32 {
    (m.xp as f32 * (1.0 + depth * 0.35)) as u32
}
