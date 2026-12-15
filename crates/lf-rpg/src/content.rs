//! Aetheria content database — classes, monsters, bosses, items, recipes,
//! quests, NPCs, shops, worlds. Shared by server (authority) and clients (UI).

use crate::{BuildDef, ItemKind, MonsterDef, QuestDef, QuestTy, Recipe, Slot, SpecialKind, Drop, BUILDS};
use lf_core::rgb;

// ---------------------------------------------------------------------------
// Classes
// ---------------------------------------------------------------------------
pub struct ClassDef {
    pub key: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub color: u32,
    pub ranged_basic: bool,
}
pub const CLASSES: [ClassDef; 4] = [
    ClassDef { key: "knight", name: "Knight", desc: "High HP & armor. Wide cleaves, stuns.", color: rgb(90, 130, 220), ranged_basic: false },
    ClassDef { key: "mage", name: "Mage", desc: "Glass cannon. Bolts, frost, blink.", color: rgb(169, 111, 224), ranged_basic: true },
    ClassDef { key: "rogue", name: "Rogue", desc: "Crits & dodge. Backstabs, smoke.", color: rgb(94, 194, 106), ranged_basic: false },
    ClassDef { key: "archer", name: "Archer", desc: "Ranged damage. Arrows, storms.", color: rgb(240, 150, 70), ranged_basic: true },
];

// ---------------------------------------------------------------------------
// Mounts — rideable companions. Id 0 means "on foot" (never listed); real
// mounts start at 1. Add an entry to extend the stable (wolves, drakes, ...):
// the sim speed math, wire sync and the client ride-cycle all key off `id`.
// A mount carries two gaits — walking (walk_mult) and running (speed_mult);
// the RUN toggle switches between them while ridden (it never stacks).
// ---------------------------------------------------------------------------
pub struct MountDef {
    pub id: u8, // wire id: 0 = foot, 1.. = this table
    pub key: &'static str,
    pub name: &'static str,
    pub speed_mult: f32, // multiplier while ridden at a run (the fast gait)
    pub walk_mult: f32, // multiplier while walking (the slow gait)
}
pub const MOUNTS: [MountDef; 1] = [
    MountDef { id: 1, key: "horse", name: "Horse", speed_mult: 3.0, walk_mult: 1.5 },
];
/// mount lookup by wire id (None = on foot / unknown)
pub fn mount_def(id: u8) -> Option<&'static MountDef> {
    MOUNTS.iter().find(|m| m.id == id)
}
/// speed multiplier for a mount id (1.0 on foot)
pub fn mount_speed_mult(id: u8) -> f32 {
    mount_def(id).map(|m| m.speed_mult).unwrap_or(1.0)
}

// ---------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------
pub struct ItemDef {
    pub key: &'static str,
    pub name: &'static str,
    pub kind: ItemKind,
    pub slot: Option<Slot>,
    pub atk: f32,
    pub def: f32,
    pub hp: f32,
    pub mp: f32,
    pub crit: f32,
    pub dodge: f32,
    pub heal: f32,
    pub mana: f32,
    pub val: u32,
}
use ItemDef as I;

const ITEMS: &[I] = &[
    // ---- materials
    I { key: "wood", name: "Wood", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 2 },
    I { key: "stone", name: "Stone", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 2 },
    I { key: "iron", name: "Iron Ore", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 5 },
    I { key: "herb", name: "Healing Herb", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 3 },
    I { key: "slime_gel", name: "Slime Gel", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 2 },
    I { key: "wolf_pelt", name: "Wolf Pelt", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 3 },
    I { key: "cloth", name: "Cloth", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 2 },
    I { key: "leather", name: "Leather", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 4 },
    I { key: "bone", name: "Bone", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 3 },
    I { key: "gem", name: "Raw Gem", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 8 },
    I { key: "enchant_crystal", name: "Enchant Crystal", kind: ItemKind::Material, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 25 },
    // ---- weapons
    I { key: "sword_wood", name: "Wooden Sword", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 3.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 8 },
    I { key: "dagger_wood", name: "Wooden Dagger", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 2.5, def: 0.0, hp: 0.0, mp: 0.0, crit: 3.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 7 },
    I { key: "bow_wood", name: "Hunting Bow", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 3.2, def: 0.0, hp: 0.0, mp: 0.0, crit: 2.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 9 },
    I { key: "staff_wood", name: "Oak Staff", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 2.8, def: 0.0, hp: 0.0, mp: 12.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 8 },
    I { key: "sword_iron", name: "Iron Sword", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 7.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 28 },
    I { key: "dagger_steel", name: "Steel Dagger", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 6.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 6.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 26 },
    I { key: "bow_hunt", name: "Longbow", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 6.8, def: 0.0, hp: 0.0, mp: 0.0, crit: 5.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 30 },
    I { key: "staff_arcane", name: "Arcane Staff", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 6.5, def: 0.0, hp: 0.0, mp: 22.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 32 },
    I { key: "sword_runed", name: "Runed Greatsword", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 13.0, def: 0.0, hp: 8.0, mp: 0.0, crit: 2.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 90 },
    I { key: "dagger_shadow", name: "Shadow Fang", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 11.5, def: 0.0, hp: 0.0, mp: 0.0, crit: 12.0, dodge: 4.0, heal: 0.0, mana: 0.0, val: 85 },
    I { key: "bow_wind", name: "Windcaller Bow", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 12.5, def: 0.0, hp: 0.0, mp: 6.0, crit: 9.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 88 },
    I { key: "staff_ember", name: "Ember Staff", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 12.0, def: 0.0, hp: 0.0, mp: 34.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 92 },
    I { key: "sword_dragon", name: "Dragonslayer", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 22.0, def: 0.0, hp: 24.0, mp: 0.0, crit: 6.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 420 },
    I { key: "sword_undying", name: "Blade of the Undying", kind: ItemKind::Weapon, slot: Some(Slot::Weapon), atk: 34.0, def: 4.0, hp: 40.0, mp: 30.0, crit: 10.0, dodge: 5.0, heal: 0.0, mana: 0.0, val: 1500 },
    // ---- armor
    I { key: "vest_leather", name: "Leather Vest", kind: ItemKind::Armor, slot: Some(Slot::Armor), atk: 0.0, def: 3.0, hp: 12.0, mp: 0.0, crit: 0.0, dodge: 1.0, heal: 0.0, mana: 0.0, val: 12 },
    I { key: "robe_cloth", name: "Cloth Robe", kind: ItemKind::Armor, slot: Some(Slot::Armor), atk: 0.0, def: 2.5, hp: 6.0, mp: 16.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 12 },
    I { key: "mail_iron", name: "Iron Cuirass", kind: ItemKind::Armor, slot: Some(Slot::Armor), atk: 0.0, def: 7.5, hp: 26.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 55 },
    I { key: "mail_scale", name: "Scale Mail", kind: ItemKind::Armor, slot: Some(Slot::Armor), atk: 0.0, def: 8.5, hp: 30.0, mp: 4.0, crit: 0.0, dodge: 2.0, heal: 0.0, mana: 0.0, val: 60 },
    I { key: "robe_arcane", name: "Mystic Robe", kind: ItemKind::Armor, slot: Some(Slot::Armor), atk: 0.0, def: 5.0, hp: 16.0, mp: 34.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 62 },
    I { key: "plate_runed", name: "Runed Plate", kind: ItemKind::Armor, slot: Some(Slot::Armor), atk: 2.0, def: 14.0, hp: 52.0, mp: 10.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 150 },
    I { key: "armor_dragon", name: "Dragonscale Aegis", kind: ItemKind::Armor, slot: Some(Slot::Armor), atk: 0.0, def: 24.0, hp: 90.0, mp: 20.0, crit: 0.0, dodge: 3.0, heal: 0.0, mana: 0.0, val: 480 },
    I { key: "armor_undying", name: "Aegis of the Undying", kind: ItemKind::Armor, slot: Some(Slot::Armor), atk: 6.0, def: 36.0, hp: 140.0, mp: 60.0, crit: 4.0, dodge: 6.0, heal: 0.0, mana: 0.0, val: 1600 },
    // ---- trinkets
    I { key: "ring_hp", name: "Ring of Vitality", kind: ItemKind::Trinket, slot: Some(Slot::Trinket), atk: 0.0, def: 0.0, hp: 18.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 30 },
    I { key: "amulet_atk", name: "Warrior's Amulet", kind: ItemKind::Trinket, slot: Some(Slot::Trinket), atk: 4.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 3.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 34 },
    I { key: "pendant_mp", name: "Sage's Pendant", kind: ItemKind::Trinket, slot: Some(Slot::Trinket), atk: 0.0, def: 0.0, hp: 0.0, mp: 26.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.0, val: 32 },
    I { key: "charm_crit", name: "Hunter's Charm", kind: ItemKind::Trinket, slot: Some(Slot::Trinket), atk: 2.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 8.0, dodge: 3.0, heal: 0.0, mana: 0.0, val: 40 },
    I { key: "amulet_legend", name: "Aetherheart", kind: ItemKind::Trinket, slot: Some(Slot::Trinket), atk: 8.0, def: 8.0, hp: 60.0, mp: 50.0, crit: 8.0, dodge: 8.0, heal: 0.0, mana: 0.0, val: 900 },
    // ---- potions
    I { key: "potion_hp1", name: "Minor Healing Potion", kind: ItemKind::Potion, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.4, mana: 0.0, val: 6 },
    I { key: "potion_hp2", name: "Major Healing Potion", kind: ItemKind::Potion, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.8, mana: 0.0, val: 18 },
    I { key: "potion_mp1", name: "Minor Mana Potion", kind: ItemKind::Potion, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 0.5, val: 6 },
    I { key: "potion_mp2", name: "Major Mana Potion", kind: ItemKind::Potion, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 0.0, mana: 1.0, val: 18 },
    I { key: "elixir", name: "Elixir of Dawn", kind: ItemKind::Potion, slot: None, atk: 0.0, def: 0.0, hp: 0.0, mp: 0.0, crit: 0.0, dodge: 0.0, heal: 1.0, mana: 1.0, val: 90 },
];

pub fn item_def(key: &str) -> &'static I {
    ITEMS.iter().find(|i| i.key == key).unwrap_or(&ITEMS[0])
}
pub const ITEM_COUNT: usize = ITEMS.len();

// ---------------------------------------------------------------------------
// Monsters & bosses
// ---------------------------------------------------------------------------
pub const MONSTERS: &[MonsterDef] = &[
    MonsterDef {
        key: "slime", name: "Slime", tier: 1, hp: 26.0, atk: 5.0, def: 1.0, spd: 1.4, rge: 1.3, aggro: 5.0,
        xp: 8, gold: (1, 4), size: 0.55, ranged: false, special: SpecialKind::None, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "slime_gel", chance: 0.6, cnt: (1, 2) }, Drop { key: "cloth", chance: 0.25, cnt: (1, 1) }],
    },
    MonsterDef {
        key: "goblin", name: "Goblin", tier: 1, hp: 34.0, atk: 7.0, def: 2.0, spd: 2.4, rge: 1.5, aggro: 7.0,
        xp: 12, gold: (2, 7), size: 0.7, ranged: false, special: SpecialKind::None, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "cloth", chance: 0.5, cnt: (1, 2) }, Drop { key: "wood", chance: 0.3, cnt: (1, 2) }, Drop { key: "sword_wood", chance: 0.04, cnt: (1, 1) }],
    },
    MonsterDef {
        key: "wolf", name: "Dire Wolf", tier: 2, hp: 52.0, atk: 10.0, def: 3.0, spd: 3.6, rge: 1.4, aggro: 9.0,
        xp: 20, gold: (3, 9), size: 0.8, ranged: false, special: SpecialKind::Charge, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "wolf_pelt", chance: 0.55, cnt: (1, 2) }, Drop { key: "leather", chance: 0.4, cnt: (1, 1) }],
    },
    MonsterDef {
        key: "skeleton", name: "Skeleton", tier: 2, hp: 60.0, atk: 11.0, def: 5.0, spd: 2.2, rge: 1.6, aggro: 8.0,
        xp: 26, gold: (4, 11), size: 0.75, ranged: false, special: SpecialKind::None, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "bone", chance: 0.6, cnt: (1, 3) }, Drop { key: "iron", chance: 0.2, cnt: (1, 1) }],
    },
    MonsterDef {
        key: "scorpion", name: "Scorpion", tier: 2, hp: 58.0, atk: 12.0, def: 4.0, spd: 2.6, rge: 1.5, aggro: 6.5,
        xp: 26, gold: (4, 10), size: 0.8, ranged: false, special: SpecialKind::None, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "stone", chance: 0.5, cnt: (1, 2) }, Drop { key: "gem", chance: 0.08, cnt: (1, 1) }],
    },
    MonsterDef {
        key: "bandit", name: "Bandit", tier: 2, hp: 64.0, atk: 12.0, def: 5.0, spd: 2.8, rge: 1.6, aggro: 8.0,
        xp: 28, gold: (8, 20), size: 0.75, ranged: true, special: SpecialKind::Bolt, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "cloth", chance: 0.5, cnt: (1, 2) }, Drop { key: "dagger_wood", chance: 0.03, cnt: (1, 1) }],
    },
    MonsterDef {
        key: "wisp", name: "Frost Wisp", tier: 3, hp: 80.0, atk: 14.0, def: 4.0, spd: 3.0, rge: 7.0, aggro: 9.0,
        xp: 40, gold: (6, 16), size: 0.7, ranged: true, special: SpecialKind::Bolt, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "gem", chance: 0.18, cnt: (1, 2) }, Drop { key: "herb", chance: 0.35, cnt: (1, 2) }],
    },
    MonsterDef {
        key: "orc", name: "Orc Bruiser", tier: 3, hp: 120.0, atk: 17.0, def: 8.0, spd: 2.4, rge: 1.7, aggro: 8.0,
        xp: 52, gold: (10, 26), size: 0.95, ranged: false, special: SpecialKind::Slam, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "iron", chance: 0.45, cnt: (1, 2) }, Drop { key: "bone", chance: 0.4, cnt: (1, 2) }],
    },
    MonsterDef {
        key: "wraith", name: "Wraith", tier: 3, hp: 95.0, atk: 18.0, def: 6.0, spd: 2.9, rge: 2.2, aggro: 9.0,
        xp: 55, gold: (8, 22), size: 0.8, ranged: false, special: SpecialKind::Drain, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "enchant_crystal", chance: 0.1, cnt: (1, 1) }, Drop { key: "gem", chance: 0.3, cnt: (1, 2) }],
    },
    MonsterDef {
        key: "ogre", name: "Ogre", tier: 3, hp: 170.0, atk: 20.0, def: 9.0, spd: 2.0, rge: 1.9, aggro: 7.0,
        xp: 66, gold: (12, 30), size: 1.15, ranged: false, special: SpecialKind::Charge, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "bone", chance: 0.5, cnt: (2, 3) }, Drop { key: "iron", chance: 0.3, cnt: (1, 2) }],
    },
    MonsterDef {
        key: "drake", name: "Sand Drake", tier: 4, hp: 210.0, atk: 24.0, def: 11.0, spd: 3.0, rge: 8.0, aggro: 10.0,
        xp: 95, gold: (18, 45), size: 1.0, ranged: true, special: SpecialKind::Enrage, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "gem", chance: 0.35, cnt: (1, 3) }, Drop { key: "enchant_crystal", chance: 0.12, cnt: (1, 1) }],
    },
    MonsterDef {
        key: "golem", name: "Stone Golem", tier: 4, hp: 300.0, atk: 22.0, def: 18.0, spd: 1.6, rge: 1.9, aggro: 7.0,
        xp: 110, gold: (20, 50), size: 1.2, ranged: false, special: SpecialKind::Slam, summon_key: "", boss: false, humanoid: false,
        drops: &[Drop { key: "iron", chance: 0.55, cnt: (2, 3) }, Drop { key: "stone", chance: 0.6, cnt: (2, 4) }, Drop { key: "enchant_crystal", chance: 0.14, cnt: (1, 1) }],
    },
    // ---------------- ENEMY NPCS (humanoid hostiles: red bar, name label and
    // a carried gear inventory — every drop is a 100% roll, so killing one
    // drops its whole inventory into the loot pile for the killer)
    MonsterDef {
        key: "foe_marauder", name: "Marauder", tier: 1, hp: 48.0, atk: 9.0, def: 3.0, spd: 2.6, rge: 1.5, aggro: 8.0,
        xp: 16, gold: (4, 12), size: 0.8, ranged: false, special: SpecialKind::None, summon_key: "", boss: false, humanoid: true,
        drops: &[Drop { key: "sword_wood", chance: 1.0, cnt: (1, 1) }, Drop { key: "potion_hp1", chance: 1.0, cnt: (1, 2) }],
    },
    MonsterDef {
        key: "foe_archer", name: "Mercenary", tier: 1, hp: 42.0, atk: 10.0, def: 2.0, spd: 2.4, rge: 6.0, aggro: 9.0,
        xp: 18, gold: (5, 14), size: 0.78, ranged: true, special: SpecialKind::Bolt, summon_key: "", boss: false, humanoid: true,
        drops: &[Drop { key: "bow_wood", chance: 1.0, cnt: (1, 1) }, Drop { key: "potion_hp1", chance: 1.0, cnt: (1, 2) }],
    },
    MonsterDef {
        key: "foe_soldier", name: "Soldier", tier: 2, hp: 85.0, atk: 14.0, def: 6.0, spd: 2.6, rge: 1.6, aggro: 8.0,
        xp: 30, gold: (8, 20), size: 0.85, ranged: false, special: SpecialKind::None, summon_key: "", boss: false, humanoid: true,
        drops: &[Drop { key: "sword_iron", chance: 1.0, cnt: (1, 1) }, Drop { key: "potion_hp1", chance: 1.0, cnt: (1, 2) }],
    },
    MonsterDef {
        key: "foe_knight", name: "Dark Knight", tier: 3, hp: 140.0, atk: 19.0, def: 10.0, spd: 2.7, rge: 1.6, aggro: 9.0,
        xp: 55, gold: (14, 30), size: 0.9, ranged: false, special: SpecialKind::Slam, summon_key: "", boss: false, humanoid: true,
        drops: &[Drop { key: "sword_iron", chance: 1.0, cnt: (1, 1) }, Drop { key: "mail_scale", chance: 1.0, cnt: (1, 1) }, Drop { key: "potion_hp2", chance: 0.5, cnt: (1, 1) }],
    },
    MonsterDef {
        key: "foe_reaper", name: "Reaper", tier: 4, hp: 200.0, atk: 25.0, def: 13.0, spd: 3.0, rge: 1.7, aggro: 10.0,
        xp: 90, gold: (20, 45), size: 0.95, ranged: false, special: SpecialKind::Charge, summon_key: "", boss: false, humanoid: true,
        drops: &[Drop { key: "dagger_steel", chance: 1.0, cnt: (1, 1) }, Drop { key: "mail_scale", chance: 1.0, cnt: (1, 1) }, Drop { key: "elixir", chance: 0.4, cnt: (1, 1) }],
    },
    // ---------------- BOSSES (way harder, rarer loot)
    MonsterDef {
        key: "boss_gromlok", name: "Gromlok the Thornfather", tier: 6, hp: 950.0, atk: 30.0, def: 14.0, spd: 2.6, rge: 2.2, aggro: 11.0,
        xp: 400, gold: (120, 260), size: 1.7, ranged: false, special: SpecialKind::Charge, summon_key: "goblin", boss: true, humanoid: false,
        drops: &[
            Drop { key: "sword_runed", chance: 0.5, cnt: (1, 1) },
            Drop { key: "enchant_crystal", chance: 1.0, cnt: (2, 4) },
            Drop { key: "gem", chance: 1.0, cnt: (3, 6) },
            Drop { key: "armor_dragon", chance: 0.18, cnt: (1, 1) },
        ],
    },
    MonsterDef {
        key: "boss_pharaoh", name: "The Bone Pharaoh", tier: 6, hp: 1150.0, atk: 34.0, def: 16.0, spd: 2.4, rge: 9.0, aggro: 12.0,
        xp: 500, gold: (150, 320), size: 1.35, ranged: true, special: SpecialKind::Summon, summon_key: "skeleton", boss: true, humanoid: false,
        drops: &[
            Drop { key: "sword_dragon", chance: 0.5, cnt: (1, 1) },
            Drop { key: "enchant_crystal", chance: 1.0, cnt: (2, 4) },
            Drop { key: "gem", chance: 1.0, cnt: (3, 6) },
            Drop { key: "charm_crit", chance: 0.4, cnt: (1, 1) },
            Drop { key: "elixir", chance: 0.35, cnt: (1, 2) },
        ],
    },
    MonsterDef {
        key: "boss_varkas", name: "Varkas the Frost Tyrant", tier: 6, hp: 1400.0, atk: 38.0, def: 18.0, spd: 2.8, rge: 9.0, aggro: 12.0,
        xp: 650, gold: (180, 400), size: 1.5, ranged: true, special: SpecialKind::EnrageSummon, summon_key: "wisp", boss: true, humanoid: false,
        drops: &[
            Drop { key: "staff_ember", chance: 0.5, cnt: (1, 1) },
            Drop { key: "enchant_crystal", chance: 1.0, cnt: (3, 5) },
            Drop { key: "gem", chance: 1.0, cnt: (4, 7) },
            Drop { key: "armor_dragon", chance: 0.35, cnt: (1, 1) },
            Drop { key: "elixir", chance: 0.5, cnt: (1, 2) },
        ],
    },
    MonsterDef {
        key: "boss_zarthul", name: "ZARTHUL THE UNDYING", tier: 8, hp: 4200.0, atk: 46.0, def: 22.0, spd: 3.2, rge: 10.0, aggro: 14.0,
        xp: 2500, gold: (600, 1200), size: 2.2, ranged: true, special: SpecialKind::EnrageSummon, summon_key: "wraith", boss: true, humanoid: false,
        drops: &[
            Drop { key: "sword_undying", chance: 0.5, cnt: (1, 1) },
            Drop { key: "armor_undying", chance: 0.5, cnt: (1, 1) },
            Drop { key: "amulet_legend", chance: 0.6, cnt: (1, 1) },
            Drop { key: "enchant_crystal", chance: 1.0, cnt: (5, 8) },
            Drop { key: "gem", chance: 1.0, cnt: (6, 10) },
            Drop { key: "elixir", chance: 1.0, cnt: (2, 4) },
        ],
    },
];

/// dungeon entrance -> boss key (entrance 0,1,2)
pub const DUNGEON_BOSSES: [&str; 3] = ["boss_gromlok", "boss_pharaoh", "boss_varkas"];
pub const WORLD_BOSS: &str = "boss_zarthul";
pub const WORLD_BOSS_INTERVAL: f32 = 600.0; // respawn every 10 min
pub const WORLD_BOSS_ANNOUNCE: f32 = 45.0; // announce N seconds before spawn

/// monster population per zone type: (key, min, max)
pub fn spawn_table(zone: u32) -> &'static [(&'static str, u32, u32)] {
    static OVER: [(&str, u32, u32); 9] = [
        ("slime", 8, 12),
        ("goblin", 8, 12),
        ("wolf", 6, 9),
        ("scorpion", 5, 8),
        ("bandit", 4, 7),
        ("wisp", 4, 6),
        ("wraith", 3, 5),
        ("ogre", 2, 3),
        ("drake", 2, 3),
    ];
    static DG: [(&str, u32, u32); 4] = [
        ("skeleton", 5, 8),
        ("wisp", 4, 6),
        ("orc", 3, 5),
        ("golem", 2, 3),
    ];
    if zone == 0 { &OVER } else { &DG }
}

// ---------------------------------------------------------------------------
// Recipes (crafting)
// ---------------------------------------------------------------------------
pub const RECIPES: &[Recipe] = &[
    Recipe { key: "r_sword_wood", out: "sword_wood", out_count: 1, mat: &[("wood", 2)], min_level: 1 },
    Recipe { key: "r_dagger_wood", out: "dagger_wood", out_count: 1, mat: &[("wood", 2), ("cloth", 1)], min_level: 1 },
    Recipe { key: "r_bow_wood", out: "bow_wood", out_count: 1, mat: &[("wood", 3)], min_level: 1 },
    Recipe { key: "r_staff_wood", out: "staff_wood", out_count: 1, mat: &[("wood", 3), ("herb", 1)], min_level: 1 },
    Recipe { key: "r_potion_hp1", out: "potion_hp1", out_count: 1, mat: &[("herb", 2), ("slime_gel", 1)], min_level: 1 },
    Recipe { key: "r_potion_mp1", out: "potion_mp1", out_count: 1, mat: &[("herb", 2), ("cloth", 1)], min_level: 1 },
    Recipe { key: "r_vest_leather", out: "vest_leather", out_count: 1, mat: &[("leather", 2), ("cloth", 1)], min_level: 1 },
    Recipe { key: "r_robe_cloth", out: "robe_cloth", out_count: 1, mat: &[("cloth", 3), ("herb", 1)], min_level: 1 },
    Recipe { key: "r_sword_iron", out: "sword_iron", out_count: 1, mat: &[("iron", 3), ("wood", 1)], min_level: 4 },
    Recipe { key: "r_dagger_steel", out: "dagger_steel", out_count: 1, mat: &[("iron", 3), ("leather", 1)], min_level: 4 },
    Recipe { key: "r_bow_hunt", out: "bow_hunt", out_count: 1, mat: &[("wood", 2), ("leather", 2)], min_level: 4 },
    Recipe { key: "r_staff_arcane", out: "staff_arcane", out_count: 1, mat: &[("staff_wood", 1), ("gem", 2)], min_level: 5 },
    Recipe { key: "r_mail_iron", out: "mail_iron", out_count: 1, mat: &[("iron", 4), ("leather", 1)], min_level: 6 },
    Recipe { key: "r_potion_hp2", out: "potion_hp2", out_count: 1, mat: &[("potion_hp1", 1), ("herb", 3)], min_level: 6 },
    Recipe { key: "r_potion_mp2", out: "potion_mp2", out_count: 1, mat: &[("potion_mp1", 1), ("herb", 3)], min_level: 6 },
    Recipe { key: "r_ring_hp", out: "ring_hp", out_count: 1, mat: &[("gem", 1), ("herb", 2)], min_level: 7 },
    Recipe { key: "r_amulet_atk", out: "amulet_atk", out_count: 1, mat: &[("bone", 3), ("gem", 1)], min_level: 8 },
    Recipe { key: "r_mail_scale", out: "mail_scale", out_count: 1, mat: &[("bone", 3), ("iron", 2), ("leather", 1)], min_level: 9 },
    Recipe { key: "r_robe_arcane", out: "robe_arcane", out_count: 1, mat: &[("robe_cloth", 1), ("gem", 2)], min_level: 10 },
    Recipe { key: "r_bow_wind", out: "bow_wind", out_count: 1, mat: &[("bow_hunt", 1), ("gem", 2), ("wolf_pelt", 2)], min_level: 12 },
    Recipe { key: "r_sword_runed", out: "sword_runed", out_count: 1, mat: &[("sword_iron", 1), ("gem", 3)], min_level: 12 },
    Recipe { key: "r_dagger_shadow", out: "dagger_shadow", out_count: 1, mat: &[("dagger_steel", 1), ("gem", 3), ("slime_gel", 2)], min_level: 12 },
    Recipe { key: "r_plate_runed", out: "plate_runed", out_count: 1, mat: &[("mail_iron", 1), ("gem", 3), ("iron", 2)], min_level: 14 },
    Recipe { key: "r_charm_crit", out: "charm_crit", out_count: 1, mat: &[("gem", 2), ("wolf_pelt", 2)], min_level: 14 },
    Recipe { key: "r_elixir", out: "elixir", out_count: 1, mat: &[("potion_hp2", 1), ("potion_mp2", 1), ("gem", 2)], min_level: 15 },
    Recipe { key: "r_crystal", out: "enchant_crystal", out_count: 1, mat: &[("gem", 4), ("bone", 3)], min_level: 10 },
];

// ---------------------------------------------------------------------------
// Quests
// ---------------------------------------------------------------------------
pub const QUESTS: &[QuestDef] = &[
    QuestDef {
        key: "q_welcome", name: "A New Dawn", desc: "Elder Mira asks you to thin out the slimes that swarm the meadow (kill 3 Slimes).",
        giver: "mira", ty: QuestTy::Kill, target: "slime", count: 3, xp: 60, gold: 25, item: Some("potion_hp1"), next: Some("q_goblins"), repeatable: false,
    },
    QuestDef {
        key: "q_goblins", name: "Goblin Trouble", desc: "Goblins raid the caravans. Kill 8 Goblins and report back to Elder Mira.",
        giver: "mira", ty: QuestTy::Kill, target: "goblin", count: 8, xp: 120, gold: 40, item: Some("dagger_wood"), next: Some("q_wolves"), repeatable: false,
    },
    QuestDef {
        key: "q_wolves", name: "The Hungry Pack", desc: "Dire wolves hunt the forest edge. Slay 6 Dire Wolves.",
        giver: "mira", ty: QuestTy::Kill, target: "wolf", count: 6, xp: 160, gold: 55, item: Some("vest_leather"), next: Some("q_dungeon"), repeatable: false,
    },
    QuestDef {
        key: "q_dungeon", name: "The Dark Below", desc: "The western dungeon stirs with the dead. Kill 10 Skeletons within it.",
        giver: "mira", ty: QuestTy::Kill, target: "skeleton", count: 10, xp: 260, gold: 80, item: Some("sword_iron"), next: Some("q_desert"), repeatable: false,
    },
    QuestDef {
        key: "q_desert", name: "Sand and Venom", desc: "Travel south to the dunes and kill 8 Scorpions.",
        giver: "mira", ty: QuestTy::Kill, target: "scorpion", count: 8, xp: 300, gold: 90, item: Some("ring_hp"), next: Some("q_boss"), repeatable: false,
    },
    QuestDef {
        key: "q_boss", name: "Thornfather's Curse", desc: "Descend to the heart of the western dungeon and slay Gromlok the Thornfather.",
        giver: "mira", ty: QuestTy::Boss, target: "boss_gromlok", count: 1, xp: 900, gold: 250, item: Some("sword_runed"), next: Some("q_hunt"), repeatable: false,
    },
    QuestDef {
        key: "q_hunt", name: "Hunt Orders (repeatable)", desc: "The Squire posts bounties. Kill any 10 monsters and return. Reward scales with the game time.",
        giver: "squire", ty: QuestTy::Kill, target: "", count: 10, xp: 150, gold: 60, item: Some("potion_hp2"), next: None, repeatable: true,
    },
    QuestDef {
        key: "q_worldboss", name: "The Undying One", desc: "Zarthul the Undying rises in the frozen arena. Slay him before he unmake the realm.",
        giver: "king", ty: QuestTy::Boss, target: "boss_zarthul", count: 1, xp: 5000, gold: 1000, item: Some("amulet_legend"), next: None, repeatable: false,
    },
];

// ---------------------------------------------------------------------------
// Town NPCs
// ---------------------------------------------------------------------------
pub struct NpcDef {
    pub key: &'static str,
    pub name: &'static str,
    pub role: &'static str, // quest | shop | enchant | heal | king | squire
    pub lines: &'static [&'static str],
}
pub const NPCS: &[NpcDef] = &[
    NpcDef { key: "mira", name: "Elder Mira", role: "quest", lines: &[
        "Welcome, traveler. Aetheria needs hands like yours.",
        "The slimes multiply by the day... help me, will you?",
        "The dark below swallows the brave. Beware the Thornfather.",
    ] },
    NpcDef { key: "broker", name: "Broker Fen", role: "shop", lines: &[
        "Fine goods, fair prices. Have a look.",
        "Potions? Armor? I have it all.",
        "Come back when you're richer, friend.",
    ] },
    NpcDef { key: "thane", name: "Thane the Enchanter", role: "enchant", lines: &[
        "Shall we wake the soul in your gear?",
        "High enchantments glow like stars... or shatter like glass.",
        "The crystal remembers every swing.",
    ] },
    NpcDef { key: "guard", name: "Captain Aldric", role: "heal", lines: &[
        "The crown's healers rest you, soldier.",
        "Castle walls have kept this realm for a thousand years.",
        "See the throne? His Majesty has words for heroes.",
    ] },
    NpcDef { key: "king", name: "King Aldric IV", role: "king", lines: &[
        "So. The realm sends me a blade. Good.",
        "Zarthul walks the frozen north again. Stop him, and Aetheria sings of your name.",
        "The auction house below trades in fates. Use it wisely.",
    ] },
    NpcDef { key: "squire", name: "Squire Pim", role: "squire", lines: &[
        "Bounties on the board! Anything counts!",
        "Ten kills and I'll pay out, no questions.",
        "The world boss is back... or coming. Watch the north!",
    ] },
];

// ---------------------------------------------------------------------------
// Shop stock (Broker Fen) — (key, buy price)
// ---------------------------------------------------------------------------
pub const SHOP_STOCK: &[(&str, u32)] = &[
    ("potion_hp1", 6),
    ("potion_mp1", 6),
    ("potion_hp2", 18),
    ("potion_mp2", 18),
    ("wood", 2),
    ("cloth", 2),
    ("herb", 3),
    ("sword_wood", 10),
    ("dagger_wood", 9),
    ("bow_wood", 11),
    ("staff_wood", 10),
    ("vest_leather", 16),
    ("robe_cloth", 16),
    ("ring_hp", 40),
];

// ---------------------------------------------------------------------------
// Worlds (server rooms)
// ---------------------------------------------------------------------------
pub struct WorldDef {
    pub key: &'static str,
    pub name: &'static str,
    pub seed: u32,
}
pub const WORLDS: [WorldDef; 3] = [
    WorldDef { key: "prime", name: "Aetheria Prime", seed: 1337 },
    WorldDef { key: "ember", name: "Emberfall", seed: 4242 },
    WorldDef { key: "frost", name: "Frostmere", seed: 9001 },
];

// ---------------------------------------------------------------------------
// Bot player personas (AI players who live in the world)
// ---------------------------------------------------------------------------
pub struct BotDef {
    pub name: &'static str,
    pub cls: u32,
    pub style: u32, // 0 hunter, 1 trader, 2 raider
}
pub const BOTS: [BotDef; 8] = [
    BotDef { name: "Ironmaw", cls: 0, style: 2 },
    BotDef { name: "Sylvara", cls: 1, style: 0 },
    BotDef { name: "Rix", cls: 2, style: 0 },
    BotDef { name: "Bramble", cls: 3, style: 1 },
    BotDef { name: "Ostrid", cls: 0, style: 1 },
    BotDef { name: "Nyx", cls: 1, style: 2 },
    BotDef { name: "Cobb", cls: 3, style: 0 },
    BotDef { name: "Mirelle", cls: 2, style: 1 },
];

pub fn build_defs() -> [BuildDef; 6] {
    BUILDS
}
