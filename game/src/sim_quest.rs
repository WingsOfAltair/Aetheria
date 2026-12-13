//! Quest system: bank (built-in + 150 generated across levels 1–50),
//! progress hooks (kill / pickup / reach / talk), accept / abandon / turn-in.

use lf_core::Rng;
use lf_rpg::{QuestDef, QuestTy, QUESTS, DUNGEON_BOSSES, WORLD_BOSS};
use crate::events::SimEvent;
use crate::sim::{Player, WorldSim, tier_perks};

#[derive(Clone, Debug)]
pub struct Quest {
    pub key: String,
    pub name: String,
    pub desc: String,
    pub giver: String,
    pub ty: QuestTy,
    /// monster key (Kill/Boss) or material key (Kill used for gathering)
    /// or location tag (Reach): save_camp | castle | arena | dungeon_0..2
    pub target: String,
    pub count: u32,
    pub xp: u32,
    pub gold: u32,
    pub item: Option<String>,
    pub next: Option<String>,
    pub repeatable: bool,
    pub min_level: u32,
    pub generated: bool,
}

#[derive(Clone, Debug, Default)]
pub struct QuestSlot {
    pub status: u8,  // 0 locked, 1 active, 2 ready (turn in), 3 done
    pub count: u32,
    pub done_t: f32, // world time of last completion (repeatable cooldown)
}

/// max simultaneous active quests (base, tier adds more)
pub const QUEST_CAP: usize = 8;
pub const REPEAT_COOLDOWN: f32 = 300.0;

impl Quest {
    pub fn from(d: &QuestDef) -> Self {
        let min_level = match d.key {
            "q_welcome" | "q_hunt" => 1,
            "q_goblins" => 2,
            "q_wolves" => 3,
            "q_dungeon" => 6,
            "q_desert" => 8,
            "q_boss" => 10,
            "q_worldboss" => 40,
            _ => 1,
        };
        Quest {
            key: d.key.to_string(),
            name: d.name.to_string(),
            desc: d.desc.to_string(),
            giver: d.giver.to_string(),
            ty: d.ty,
            target: d.target.to_string(),
            count: d.count,
            xp: d.xp,
            gold: d.gold,
            item: d.item.map(|s| s.to_string()),
            next: d.next.map(|s| s.to_string()),
            repeatable: d.repeatable,
            min_level,
            generated: false,
        }
    }
}

/// Full quest bank: built-in + 150 generated (3 per level for 1..=50).
pub fn quest_bank(seed: u32) -> Vec<Quest> {
    let mut out: Vec<Quest> = QUESTS.iter().map(Quest::from).collect();
    let mut rng = Rng::new(seed ^ 0x5EED);
    out.extend(generate(&mut rng));
    out
}

// ---------------------------------------------------------------------------
// Generated quest content (deterministic per seed)
// ---------------------------------------------------------------------------
fn kill_target(level: u32) -> &'static str {
    match level {
        1..=5 => if level % 2 == 0 { "goblin" } else { "slime" },
        6..=15 => match level % 4 {
            0 => "bandit",
            1 => "wolf",
            2 => "skeleton",
            _ => "scorpion",
        },
        16..=27 => match level % 3 {
            0 => "orc",
            1 => "wisp",
            _ => "wraith",
        },
        28..=40 => match level % 3 {
            0 => "ogre",
            1 => "drake",
            _ => "golem",
        },
        _ => match level % 3 {
            0 => "golem",
            1 => "drake",
            _ => "ogre",
        },
    }
}

fn mat_target(level: u32) -> &'static str {
    match level {
        1..=5 => match level % 3 {
            0 => "wood",
            1 => "herb",
            _ => "slime_gel",
        },
        6..=15 => match level % 4 {
            0 => "wolf_pelt",
            1 => "bone",
            2 => "cloth",
            _ => "leather",
        },
        16..=30 => match level % 3 {
            0 => "iron",
            1 => "gem",
            _ => "bone",
        },
        _ => if level % 2 == 0 { "gem" } else { "enchant_crystal" },
    }
}

fn loc_target(level: u32) -> &'static str {
    match level % 6 {
        0 => "save_camp",
        1 => "castle",
        2 => "arena",
        3 => "dungeon_0",
        4 => "dungeon_1",
        _ => "dungeon_2",
    }
}

fn reward_item(level: u32) -> &'static str {
    match level {
        1..=9 => match level % 3 {
            0 => "potion_hp1",
            1 => "potion_mp1",
            _ => "potion_hp1",
        },
        10..=19 => match level % 3 {
            0 => "potion_hp2",
            1 => "potion_mp2",
            _ => "ring_hp",
        },
        20..=29 => match level % 3 {
            0 => "amulet_atk",
            1 => "pendant_mp",
            _ => "charm_crit",
        },
        30..=39 => match level % 3 {
            0 => "sword_runed",
            1 => "mail_iron",
            _ => "dagger_steel",
        },
        _ => match level % 3 {
            0 => "elixir",
            1 => "charm_crit",
            _ => "enchant_crystal",
        },
    }
}

fn generate(_rng: &mut Rng) -> Vec<Quest> {
    let mut out = Vec::with_capacity(150);
    for L in 1..=50u32 {
        let lvl = L as f32;
        // ---- kill quest
        let k = format!("g_{}k", L);
        let target = kill_target(L);
        let name = format!("Hunt: {} (Lv {})", lf_rpg::monster(target).map(|m| m.name).unwrap_or(target), L);
        let desc = format!(
            "Bounties in town ask for the removal of {} ({} needed).",
            lf_rpg::monster(target).map(|m| m.name).unwrap_or(target),
            4 + (L / 5).min(14)
        );
        out.push(Quest {
            key: k.clone(),
            name,
            desc,
            giver: "mira".into(),
            ty: QuestTy::Kill,
            target: target.into(),
            count: 4 + (L / 5).min(14),
            xp: (20.0 + lvl * 14.0).round() as u32,
            gold: (12.0 + lvl * 6.0).round() as u32,
            item: if L % 3 == 1 { Some(reward_item(L).into()) } else { None },
            next: Some(format!("g_{}g", L)),
            repeatable: false,
            min_level: L,
            generated: true,
        });
        // ---- gather quest
        let g = format!("g_{}g", L);
        let mat = mat_target(L);
        let mname = lf_rpg::item_def(mat).name;
        out.push(Quest {
            key: g.clone(),
            name: format!("Gathering: {} (Lv {})", mname, L),
            desc: format!("Collect {} {} from the wilds or loot.{}", 5 + (L / 4).min(15), mname, if L % 5 == 0 { " The caravan pays well." } else { "" }),
            giver: "squire".into(),
            ty: QuestTy::Kill, // progress via pickup hook (target is a material key)
            target: mat.into(),
            count: 5 + (L / 4).min(15),
            xp: (15.0 + lvl * 10.0).round() as u32,
            gold: (10.0 + lvl * 5.0).round() as u32,
            item: if L % 5 == 0 { Some(reward_item(L).into()) } else { None },
            next: Some(format!("g_{}r", L)),
            repeatable: false,
            min_level: L,
            generated: true,
        });
        // ---- boss every 10th level, else travel
        let r = format!("g_{}r", L);
        if L % 10 == 0 {
            let bkey = if L == 50 { WORLD_BOSS } else { DUNGEON_BOSSES[((L / 10 - 1) as usize) % 3] };
            let bname = lf_rpg::monster(bkey).map(|m| m.name).unwrap_or(bkey);
            out.push(Quest {
                key: r.clone(),
                name: format!("Boss Trial: {} (Lv {})", bname, L),
                desc: format!("Prove yourself: slay {} in {}.", bname, if L == 50 { "the frozen arena" } else { "its dungeon" }),
                giver: if L == 50 { "king".into() } else { "guard".into() },
                ty: QuestTy::Boss,
                target: bkey.into(),
                count: 1,
                xp: (400.0 + lvl * 45.0).round() as u32,
                gold: (120.0 + lvl * 25.0).round() as u32,
                item: Some(reward_item(L.max(15)).into()),
                next: if L < 50 { Some(format!("g_{}_k", L + 1)) } else { Some("q_worldboss".into()) },
                repeatable: false,
                min_level: L,
                generated: true,
            });
        } else {
            let loc = loc_target(L);
            let lname = match loc {
                "save_camp" => "the save camp in Aetheria",
                "castle" => "the royal castle",
                "arena" => "the northern arena",
                "dungeon_0" => "the western dungeon gate",
                "dungeon_1" => "the desert dungeon gate",
                _ => "the northern dungeon gate",
            };
            out.push(Quest {
                key: r.clone(),
                name: format!("Travel: to {} (Lv {})", lname.split(' ').last().unwrap_or(lname), L),
                desc: format!("Scout the land: travel to {} and stand in the zone.", lname),
                giver: if L % 2 == 0 { "guard".into() } else { "king".into() },
                ty: QuestTy::Reach,
                target: loc.into(),
                count: 1,
                xp: (25.0 + lvl * 12.0).round() as u32,
                gold: (15.0 + lvl * 7.0).round() as u32,
                item: if L % 7 == 0 { Some(reward_item(L).into()) } else { None },
                next: if L < 50 { Some(format!("g_{}_k", L + 1)) } else { Some("q_worldboss".into()) },
                repeatable: false,
                min_level: L,
                generated: true,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Progress hooks — called by the sim
// ---------------------------------------------------------------------------
/// bump progress for an active quest key; returns true when it just became ready
fn bump(sim: &mut WorldSim, pid: u32, key: &str) -> bool {
    let Some((qname, qcount)) = sim.quest(key).map(|q| (q.name.clone(), q.count)) else {
        return false;
    };
    let mut ready = false;
    if let Some(p) = sim.player_mut(pid) {
        if let Some(s) = p.quests.get_mut(key) {
            if s.status == 1 {
                s.count = (s.count + 1).min(qcount);
                if s.count >= qcount {
                    s.status = 2;
                    ready = true;
                }
            }
        }
    }
    if ready {
        sim.ev(SimEvent::QuestReady { id: pid, key: key.to_string() });
        sim.ev(SimEvent::QuestProg { id: pid, key: key.to_string(), n: qcount });
        let _ = qname;
    } else if let Some(p) = sim.player(pid) {
        let (emit, n) = if sim.quest(key).is_some() && p.quests.get(key).map(|s| s.status).unwrap_or(0) == 1 {
            (true, p.quests[key].count)
        } else {
            (false, 0)
        };
        if emit {
            sim.ev(SimEvent::QuestProg { id: pid, key: key.to_string(), n });
        }
    }
    ready
}

pub fn on_kill(sim: &mut WorldSim, killer: u32, mon_key: &str) {
    if let Some(p) = sim.player(killer) {
        let mut keys: Vec<String> = Vec::new();
        for (k, s) in &p.quests {
            if s.status != 1 {
                continue;
            }
            if let Some(q) = sim.quest(k) {
                if q.ty == QuestTy::Kill && (q.target.is_empty() || q.target == mon_key) {
                    keys.push(k.clone());
                } else if q.ty == QuestTy::Boss && q.target == mon_key {
                    keys.push(k.clone());
                }
            }
        }
        for k in keys {
            bump(sim, killer, &k);
        }
    }
}

pub fn on_pickup(sim: &mut WorldSim, pid: u32, item_key: &str) {
    if let Some(p) = sim.player(pid) {
        let mut keys: Vec<String> = Vec::new();
        for (k, s) in &p.quests {
            if s.status != 1 {
                continue;
            }
            if let Some(q) = sim.quest(k) {
                // gather quests: Kill type whose target is a material key
                if q.ty == QuestTy::Kill && !q.target.is_empty() && lf_rpg::monster(&q.target).is_none() && q.target == item_key {
                    keys.push(k.clone());
                }
            }
        }
        for k in keys {
            bump(sim, pid, &k);
        }
    }
}

/// called when a player enters a named location zone
pub fn on_reach(sim: &mut WorldSim, pid: u32) {
    let p = match sim.player(pid) {
        Some(p) => p,
        None => return,
    };
    let (zone, x, y) = (p.zone, p.x, p.y);
    let at = |loc: &str| -> bool {
        match loc {
            "save_camp" => sim.is_save_camp(zone, x, y),
            "castle" => zone == 0 && {
                if let Some(t) = sim.zones[0].town.as_ref() {
                    dist2d(x, y, t.throne.0 as f32 + 0.5, t.throne.1 as f32 + 0.5) < 20.0
                } else {
                    false
                }
            },
            "arena" => zone == 0 && {
                if let Some(t) = sim.zones[0].town.as_ref() {
                    let t = *t;
                    dist2d(x, y, t.arena_center.0 as f32 + 0.5, t.arena_center.1 as f32 + 0.5) < (t.arena_r as f32 + 8.0)
                } else {
                    false
                }
            },
            "dungeon_0" | "dungeon_1" | "dungeon_2" => {
                let first = match loc {
                    "dungeon_0" => 1,
                    "dungeon_1" => 5,
                    _ => 9,
                } as u32;
                zone >= first && zone <= first + 3
            }
            _ => false,
        }
    };
    let mut keys: Vec<String> = Vec::new();
    for (k, s) in &p.quests {
        if s.status != 1 {
            continue;
        }
        if let Some(q) = sim.quest(k) {
            if q.ty == QuestTy::Reach && at(&q.target) {
                keys.push(k.clone());
            }
        }
    }
    for k in keys {
        bump(sim, pid, &k);
    }
}

pub fn on_talk(sim: &mut WorldSim, p: &mut Player, npc_key: &str) {
    // talk quests
    let mut keys: Vec<String> = Vec::new();
    for (k, s) in &p.quests {
        if s.status != 1 {
            continue;
        }
        if let Some(q) = sim.quest(k) {
            if q.ty == QuestTy::Talk && q.target == npc_key {
                keys.push(k.clone());
            }
        }
    }
    for k in keys {
        bump(sim, p.id, &k);
    }
    // talking to a quest NPC turns in any ready quest automatically
    try_turn_in(sim, p.id);
}

/// reach-check for all players with active Reach quests (call from the sim step)
pub fn tick_reach(sim: &mut WorldSim) {
    let ids: Vec<u32> = sim.players.iter()
        .filter(|p| {
            !p.dead
                && p.quests.iter().any(|(k, s)| s.status == 1 && sim.quest(k).map(|q| q.ty == QuestTy::Reach).unwrap_or(false))
        })
        .map(|p| p.id)
        .collect();
    for id in ids {
        on_reach(sim, id);
    }
}

fn dist2d(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = ax - bx;
    let dy = ay - by;
    (dx * dx + dy * dy).sqrt()
}

// ---------------------------------------------------------------------------
// Accept / abandon / turn-in
// ---------------------------------------------------------------------------
pub fn do_accept(sim: &mut WorldSim, p: &mut Player, key: &str) {
    let Some(q) = sim.quest(key) else { return };
    if p.level < q.min_level {
        sim.ev(SimEvent::System { text: format!("Quest '{}' requires level {}.", q.name, q.min_level) });
        return;
    }
    let cap = tier_perks(p.tier).quest_cap;
    let active = p.quests.values().filter(|s| s.status == 1 || s.status == 2).count();
    if active >= cap && !p.quests.contains_key(key) {
        sim.ev(SimEvent::System { text: format!("Quest log full ({}). Abandon a quest first.", cap) });
        return;
    }
    let slot = p.quests.get(key);
    match slot {
        Some(s) if s.status == 3 => {
            // done: repeatable after cooldown, else re-acceptable (chain)
            if q.repeatable {
                if sim.t - s.done_t < REPEAT_COOLDOWN {
                    sim.ev(SimEvent::System { text: "The quester needs time to post new bounties.".into() });
                    return;
                }
            }
            if let Some(s2) = p.quests.get_mut(key) {
                s2.status = 1;
                s2.count = 0;
            }
            sim.ev(SimEvent::QuestProg { id: p.id, key: key.to_string(), n: 0 });
        }
        Some(s) if s.status == 1 || s.status == 2 => {
            sim.ev(SimEvent::System { text: "You already have that quest.".into() });
        }
        _ => {
            // must be near the giver
            let giver = sim.find_npc(&q.giver);
            if let Some(g) = giver {
                let d = ((p.x - g.x) * (p.x - g.x) + (p.y - g.y) * (p.y - g.y)).sqrt();
                if g.zone != p.zone || d > 3.0 {
                    sim.ev(SimEvent::System { text: format!("{} has this quest.", q.giver) });
                    return;
                }
            }
            p.quests.insert(key.to_string(), QuestSlot { status: 1, count: 0, done_t: 0.0 });
            sim.ev(SimEvent::QuestProg { id: p.id, key: key.to_string(), n: 0 });
        }
    }
}

pub fn do_abandon(sim: &mut WorldSim, p: &mut Player, key: &str) {
    if let Some(s) = p.quests.get_mut(key) {
        if s.status == 1 || s.status == 2 {
            s.status = 0;
            s.count = 0;
            sim.ev(SimEvent::System { text: "Quest abandoned.".into() });
        }
    }
}

/// turn in a ready quest at any quest NPC; returns rewards granted
pub fn try_turn_in(sim: &mut WorldSim, pid: u32) -> bool {
    let Some(p) = sim.player(pid) else { return false };
    let ready: Vec<String> = p.quests.iter().filter(|(_, s)| s.status == 2).map(|(k, _)| k.clone()).collect();
    if ready.is_empty() {
        return false;
    }
    let k = ready[0].clone();
    let Some(q) = sim.quest(&k) else { return false };
    let (xp, gold) = (q.xp, q.gold);
    let item = q.item.clone();
    let t = sim.t;
    let done = {
        let Some(p) = sim.player_mut(pid) else { return false };
        if let Some(s) = p.quests.get_mut(&k) {
            s.status = 3;
            s.done_t = t;
        }
        if let Some(ik) = item {
            let mut it = lf_rpg::item(&ik);
            let _ = &mut it;
            WorldSim::give_item(p, &it);
        }
        p.gold += gold;
        true
    };
    if done {
        sim.give_xp(pid, xp);
        sim.ev(SimEvent::QuestDone { id: pid, key: k.clone(), gold, xp });
    }
    done
}

/// convenience: location check used by the sim's portal step
pub fn on_zone_enter(sim: &mut WorldSim, pid: u32) {
    on_reach(sim, pid);
}
