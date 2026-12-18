//! Bot players — NPC AI players that imitate real online players:
//! they hunt level-appropriate monsters, gather resources, sell at Broker Fen,
//! buy potions, accept and turn in quests, and chat. Bots are full `Player`s,
//! so they obey the same authoritative rules and anti-cheat as everyone else.
//! GMs spawn them from the GM menu (custom / default / random).

use lf_core::{dist, normalize, Rng};
use lf_rpg::{ItemKind, BOTS};
use crate::events::SimEvent;
use crate::sim::{Action, DT, WorldSim};

// ---------------------------------------------------------------------------
// Brain
// ---------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct BotBrain {
    pub style: u32, // 0 hunter, 1 trader, 2 raider
    pub skill: f32, // 0.75..1.25 — personal pace multiplier
    pub decide_t: f32,
    pub state: u8, // 0 wander, 1 hunt, 2 gather, 3 travel, 4 recover
    pub target: u32,
    /// fight-foe: the player id whose hit set this bot fighting back (0 =
    /// none). Outranks `target` (the hunt) while it lives — death, a zone
    /// change or the leash dropping it ends the fight.
    pub foe_pid: u32,
    pub node_id: u32,
    pub goal_x: f32,
    pub goal_y: f32,
    pub go: bool,
    pub attack_t: f32,
    pub chat_t: f32,
    pub chat_n: u32,
    pub quest_t: f32,
}

/// a fight-foe further than this drops — the bot goes back to business
const FOE_LEASH: f32 = 16.0;

impl BotBrain {
    pub fn new(style: u32, rng: &mut Rng) -> Self {
        BotBrain {
            style,
            skill: 0.75 + rng.f32() * 0.5,
            decide_t: rng.f32() * 0.5,
            state: 0,
            target: 0,
            foe_pid: 0,
            node_id: 0,
            goal_x: 0.0,
            goal_y: 0.0,
            go: false,
            attack_t: 0.0,
            chat_t: 8.0 + rng.f32() * 40.0,
            chat_n: rng.range(0, 100),
            quest_t: 5.0 + rng.f32() * 20.0,
        }
    }
}

const CHAT_LINES: &[&str] = &[
    "anyone selling potions cheap?",
    "lfg dungeon, need a healer",
    "nice loot, congrats!",
    "who is the world boss slayer?",
    "selling herbs at the broker",
    "this spawn is brutal, watch out",
    "power store deal on runed swords is real",
    "first time in aetheria, love it here",
    "brb, grabbing food",
    "good luck with the boss",
    "anyone know a fast herb route?",
    "trade you my gems for wood",
];

const RANDOM_NAMES: &[&str] = &[
    "Aldous", "Bryna", "Cedrik", "Dara", "Edwin", "Fenna", "Garrick", "Hilda",
    "Ivor", "Jessa", "Kellan", "Lora", "Milo", "Nessa", "Oryn", "Petra",
    "Quill", "Rhea", "Soren", "Talia", "Ulric", "Vesper", "Wren", "Ysolde",
];

fn bot_name(sim: &mut WorldSim) -> String {
    let first = match sim.rng.range(0, 3) {
        0 => RANDOM_NAMES[sim.rng.range(0, RANDOM_NAMES.len() as u32) as usize],
        1 => BOTS[sim.rng.range(0, BOTS.len() as u32) as usize].name,
        _ => {
            let a = "abcdefghilmnorst".chars().nth(sim.rng.range(0, 16) as usize).unwrap_or('a');
            let b = "bcdfghlmnprstvw".chars().nth(sim.rng.range(0, 15) as usize).unwrap_or('e');
            let c = "aefilnoru".chars().nth(sim.rng.range(0, 9) as usize).unwrap_or('a');
            let s = format!("{}{}{}", a.to_uppercase().to_string(), b, c);
            return s;
        }
    };
    let suffix = sim.rng.range(1, 999);
    format!("{}{}", first, suffix)
}

// ---------------------------------------------------------------------------
// GM spawn / kick
// ---------------------------------------------------------------------------
pub fn gm_spawn_bot(
    sim: &mut WorldSim,
    gm: &crate::sim::Player,
    mode: u8,
    name: &str,
    cls: u8,
    style: u8,
    level: u16,
) {
    if !gm.gm {
        sim.ev(SimEvent::System { text: "Only GMs can spawn AI players.".into() });
        return;
    }
    let (nm, c, st, lvl) = match mode {
        1 => {
            // custom: explicit fields (255/0 = random)
            let nm = if name.is_empty() { bot_name(sim) } else { name.chars().take(20).collect::<String>() };
            (
                nm,
                if cls == 255 { sim.rng.range(0, 4) } else { cls as u32 },
                if style == 255 { sim.rng.range(0, 3) } else { style as u32 },
                if level == 0 { 1 + sim.rng.range(0, 10) } else { level as u32 },
            )
        }
        2 => {
            // fully random
            (bot_name(sim), sim.rng.range(0, 4), sim.rng.range(0, 3), 1 + sim.rng.range(0, 50))
        }
        _ => {
            // default: a known persona, level scales with world time
            let b = &BOTS[sim.rng.range(0, BOTS.len() as u32) as usize];
            let lvl = (1 + (sim.t / 1800.0) as u32).min(30);
            (b.name.to_string(), b.cls, b.style, lvl)
        }
    };
    let lvl = lvl.clamp(1, 50);
    let (z, x, y) = sim.save_point();
    let id = sim.spawn_player(nm.clone(), c.min(3), lvl, 0, None);
    let b = BotBrain::new(st.min(2), &mut sim.rng);
    let mut brain = None;
    {
        let p = match sim.player_mut(id) {
            Some(p) => p,
            None => return,
        };
        p.bot = Some(b.clone());
        p.respawn = (z, x, y);
        // gear a real player would have at this level
        let wkey = match lvl {
            1..=4 => "sword_wood",
            5..=9 => "sword_iron",
            10..=19 => "sword_steel",
            _ => "sword_runed",
        };
        let akey = match lvl {
            1..=9 => "leather_vest",
            10..=24 => "mail_iron",
            _ => "plate_runed",
        };
        let mut w = lf_rpg::item(wkey);
        w.enchant = if lvl >= 12 { lvl / 10 - 1 } else { 0 };
        let mut a = lf_rpg::item(akey);
        a.enchant = if lvl >= 20 { lvl / 10 - 2 } else { 0 };
        p.eq[0] = Some(w);
        p.eq[1] = Some(a);
        for _ in 0..3 {
            let _ = WorldSim::give_item(p, &lf_rpg::item("potion_hp1"));
        }
        if lvl > 5 {
            p.gold += lvl * 30;
        }
        sim.refresh_stats(id);
        brain = Some(b);
    }
    if let Some(br) = brain {
        let stname = match br.style {
            1 => "trader",
            2 => "raider",
            _ => "hunter",
        };
        sim.ev(SimEvent::Gm {
            text: format!("AI player {} (lv {}, {}) spawned.", nm, lvl, stname),
        });
    }
}

pub fn gm_kick_bot(sim: &mut WorldSim, gm: &crate::sim::Player, id: u32) {
    if !gm.gm {
        sim.ev(SimEvent::System { text: "Only GMs can kick AI players.".into() });
        return;
    }
    let (is_bot, name) = match sim.player(id) {
        Some(p) => (p.bot.is_some(), p.name.clone()),
        None => return,
    };
    if !is_bot {
        sim.ev(SimEvent::System { text: "That is not an AI player.".into() });
        return;
    }
    sim.remove_player(id);
    sim.ev(SimEvent::Gm { text: format!("AI player {} dismissed.", name) });
}

// ---------------------------------------------------------------------------
// Tick
// ---------------------------------------------------------------------------
pub fn bot_tick(sim: &mut WorldSim) {
    let mut i = 0;
    while i < sim.players.len() {
        let is_bot = sim.players[i].bot.is_some();
        let dead = sim.players[i].dead;
        if is_bot && !dead {
            let brain = sim.players[i].bot.clone().unwrap();
            bot_tick_one(sim, i, brain);
        }
        i += 1;
    }
}

fn bot_tick_one(sim: &mut WorldSim, idx: usize, mut brain: BotBrain) {
    let pid = sim.players[idx].id;
    let zone = sim.players[idx].zone;
    let (x, y) = (sim.players[idx].x, sim.players[idx].y);
    let gather_node = sim.players[idx].gather_node;

    // bots never linger on a UI
    if sim.players[idx].open_npc != 0 {
        sim.players[idx].open_npc = 0;
    }

    brain.decide_t -= DT;
    brain.attack_t -= DT;
    brain.chat_t -= DT;
    brain.quest_t -= DT;

    if brain.decide_t <= 0.0 {
        brain.decide_t = 0.35 + sim.rng.f32() * 0.5;
        bot_decide(sim, idx, &mut brain);
    }

    // quest turn-in: stand near any quest NPC with a ready quest
    if brain.quest_t <= 0.0 {
        brain.quest_t = 3.0 + sim.rng.f32() * 3.0;
        let ready = sim.players[idx].quests.values().any(|s| s.status == 2);
        if ready {
            let npc_id = sim.npc_at(zone, x, y, 2.6).unwrap_or(0);
            if npc_id != 0 {
                sim.add_action(pid, Action::Interact(npc_id));
                crate::sim_quest::try_turn_in(sim, pid);
                // auto-continue: accept the next quest in the chain
                bot_maybe_accept(sim, pid);
            } else {
                // walk toward the nearest quest NPC in this zone
                let mut best: Option<(f32, f32)> = None;
                let mut bd = f32::MAX;
                for n in &sim.npcs {
                    if n.zone != zone {
                        continue;
                    }
                    let d = dist(n.x, n.y, x, y);
                    if d < bd {
                        bd = d;
                        best = Some((n.x, n.y));
                    }
                }
                if let Some((gx, gy)) = best {
                    (brain.goal_x, brain.goal_y, brain.go, brain.state) = (gx, gy, true, 3);
                }
            }
        } else if sim.players[idx].quests.is_empty() && sim.rng.f32() < 0.6 {
            bot_maybe_accept(sim, pid);
        }
    }

    // chat
    if brain.chat_t <= 0.0 {
        brain.chat_t = 25.0 + sim.rng.f32() * 60.0;
        let line = CHAT_LINES[(brain.chat_n as usize + sim.rng.range(0, 3) as usize) % CHAT_LINES.len()].to_string();
        sim.add_action(pid, Action::Chat(0, String::new(), line));
        brain.chat_n += 1;
    }

    // movement toward goal
    let d = dist(x, y, brain.goal_x, brain.goal_y);
    if brain.go && d > 0.7 && gather_node == 0 {
        let (nx, ny) = normalize(brain.goal_x - x, brain.goal_y - y);
        let inp = crate::sim::Input {
            dx: if nx > 0.35 { 1 } else if nx < -0.35 { -1 } else { 0 },
            dy: if ny > 0.35 { 1 } else if ny < -0.35 { -1 } else { 0 },
        };
        if let Some(p) = sim.player_mut(pid) {
            p.inp = inp;
        }
    } else if let Some(p) = sim.player_mut(pid) {
        p.inp = crate::sim::Input { dx: 0, dy: 0 };
        // arrived
        if brain.go && d <= 0.7 {
            brain.go = false;
            bot_on_arrive(sim, idx, &mut brain);
        }
    }

    // combat — player retaliation first: a bot that got attacked fights its
    // attacker back. The foe outranks the hunt while it lives; death, a zone
    // change or the leash dropping it ends the fight.
    if brain.foe_pid != 0 {
        let foe = sim.player(brain.foe_pid).map(|f| (f.x, f.y, f.zone, f.dead));
        match foe {
            Some((fx, fy, fzone, fdead)) if !fdead && fzone == zone => {
                let d = dist(x, y, fx, fy);
                if d > FOE_LEASH {
                    brain.foe_pid = 0; // out of leash — back to business
                } else if brain.attack_t <= 0.0 {
                    let ranged = sim.players[idx].is_ranged();
                    let in_range = if ranged {
                        d <= 6.5
                    } else {
                        d <= sim.players[idx].rge + 0.7 + 0.5 * 0.4
                    };
                    if in_range {
                        sim.add_action(pid, Action::Attack(brain.foe_pid));
                        brain.attack_t = 0.5 / brain.skill;
                        if !ranged {
                            brain.go = false; // hold position while melee
                        }
                    } else {
                        (brain.goal_x, brain.goal_y, brain.go) = (fx, fy, true);
                    }
                }
            }
            _ => brain.foe_pid = 0,
        }
    }

    // combat — hunt
    if brain.target != 0 && brain.attack_t <= 0.0 {
        let (alive, mx, my, mrge) = match sim.monster(brain.target) {
            Some(m) if m.hp > 0.0 && m.zone == zone => (true, m.x, m.y, m.size),
            _ => (false, 0.0, 0.0, 0.0),
        };
        if alive {
            let d = dist(x, y, mx, my);
            let ranged = sim.players[idx].is_ranged();
            let in_range = if ranged {
                d <= 6.5
            } else {
                d <= sim.players[idx].rge + 0.7 + mrge * 0.4
            };
            if in_range {
                sim.add_action(pid, Action::Attack(brain.target));
                brain.attack_t = 0.5 / brain.skill;
                if !ranged {
                    brain.go = false; // hold position while melee
                }
            } else {
                (brain.goal_x, brain.goal_y, brain.go) = (mx, my, true);
            }
        } else {
            brain.target = 0;
        }
    }

    // the fight-foe rides p.target: the client paints the bot's bar red while
    // it is answering an attack (0 = blue "peaceful")
    sim.players[idx].target = brain.foe_pid;
    sim.players[idx].bot = Some(brain);
}

/// pick a new activity
fn bot_decide(sim: &mut WorldSim, idx: usize, brain: &mut BotBrain) {
    let (zone, x, y, level, hp, maxhp, gold) = {
        let p = &sim.players[idx];
        (p.zone, p.x, p.y, p.level, p.hp, p.maxhp, p.gold)
    };
    let style = brain.style;

    // recover first
    if hp < maxhp * 0.45 {
        let slot = {
            let p = &sim.players[idx];
            p.inv.iter().position(|i| i.kind == ItemKind::Potion && i.heal > 0.0)
        };
        if let Some(s) = slot {
            sim.add_action(sim.players[idx].id, Action::ItemUse(s as u8));
            brain.state = 4;
            brain.go = false;
            brain.target = 0;
            return;
        }
    }

    let pid = sim.players[idx].id;

    // a bot with a fight-foe keeps fighting it — no re-tasking until the foe
    // drops (death, zone change or leash)
    if brain.foe_pid != 0 {
        return;
    }

    if style == 1 {
        // ---------------- trader ----------------
        let mats = {
            let p = &sim.players[idx];
            p.inv.iter().filter(|i| i.kind == ItemKind::Material).map(|i| i.count).sum::<u32>()
        };
        if mats < 4 {
            // find a live node nearby
            let nid = sim
                .nodes
                .iter()
                .filter(|n| n.zone == zone && n.uses > 0 && dist(n.x as f32 + 0.5, n.y as f32 + 0.5, x, y) < 45.0)
                .min_by(|a, b| {
                    let da = ((a.x as f32 - x).powi(2) + (a.y as f32 - y).powi(2)) as u32;
                    let db = ((b.x as f32 - x).powi(2) + (b.y as f32 - y).powi(2)) as u32;
                    da.cmp(&db)
                })
                .map(|n| n.id);
            match nid {
                Some(nid) => {
                    brain.node_id = nid;
                    if let Some(n) = sim.nodes.iter().find(|n| n.id == nid) {
                        (brain.goal_x, brain.goal_y) = (n.x as f32 + 0.5, n.y as f32 + 0.5);
                    }
                    brain.go = true;
                    brain.state = 2;
                }
                None => wander(sim, brain, zone, x, y),
            }
        } else {
            // haul to Broker Fen
            if zone != 0 {
                let pt = sim.zones[zone as usize].portals.first();
                match pt {
                    Some(pt) => {
                        (brain.goal_x, brain.goal_y, brain.go, brain.state) =
                            (pt.x as f32 + 0.5, pt.y as f32 + 0.5, true, 3);
                    }
                    None => wander(sim, brain, zone, x, y),
                }
            } else if let Some(b) = sim.find_npc("broker") {
                if dist(b.x, b.y, x, y) < 2.0 {
                    // sell all materials (one action per stack unit; push a batch)
                    let slots: Vec<u8> = {
                        let p = &sim.players[idx];
                        p.inv
                            .iter()
                            .enumerate()
                            .filter(|(_, i)| i.kind == ItemKind::Material)
                            .take(24)
                            .map(|(i, _)| i as u8)
                            .collect()
                    };
                    for s in slots {
                        sim.add_action(pid, Action::ShopSell(s));
                    }
                    if gold > 120 {
                        sim.add_action(pid, Action::ShopBuy(0)); // potion_hp1
                    }
                    brain.state = 0;
                    brain.go = false;
                } else {
                    (brain.goal_x, brain.goal_y, brain.go, brain.state) = (b.x, b.y, true, 3);
                }
            } else {
                wander(sim, brain, zone, x, y);
            }
        }
    } else {
        // ---------------- hunter / raider ----------------
        let max_lvl = (level + if style == 2 { 8 } else { 4 }).min(50);
        let tid = sim.find_monster_near(zone, x, y, 32.0, max_lvl);
        if tid != 0 {
            brain.target = tid;
            brain.state = 1;
            brain.go = true;
        } else if brain.target != 0 {
            // keep a target find_monster_near skipped (it filters by level)
            // while it is still alive here — a monster that bit us answers
            // its bite even when it outruns our level
            let keep = sim.monster(brain.target).map(|m| m.hp > 0.0 && m.zone == zone).unwrap_or(false);
            if keep {
                brain.state = 1;
            } else {
                brain.target = 0;
                wander(sim, brain, zone, x, y);
            }
        } else {
            wander(sim, brain, zone, x, y);
        }
    }
}

fn wander(sim: &mut WorldSim, brain: &mut BotBrain, zone: u32, x: f32, y: f32) {
    if let Some((wx, wy)) = sim.random_open_tile(zone, 26.0, x, y) {
        (brain.goal_x, brain.goal_y, brain.go, brain.state) = (wx, wy, true, 0);
    }
}

/// called when a travel goal is reached
fn bot_on_arrive(sim: &mut WorldSim, idx: usize, brain: &mut BotBrain) {
    let (pid, zone, x, y) = {
        let p = &sim.players[idx];
        (p.id, p.zone, p.x, p.y)
    };
    match brain.state {
        2 => {
            // arrived at node — start gathering
            if let Some(n) = sim.nodes.iter().find(|n| n.id == brain.node_id) {
                if n.zone == zone && n.uses > 0 && dist(n.x as f32 + 0.5, n.y as f32 + 0.5, x, y) < 2.0 {
                    sim.add_action(pid, Action::Interact(n.id));
                }
            }
        }
        3 if zone == 0 => {
            // arrived in town; re-decide immediately (broker / quest NPC)
            brain.decide_t = 0.0;
        }
        _ => {}
    }
}

/// accept the next level-appropriate quest (prefer givers we stand near)
fn bot_maybe_accept(sim: &mut WorldSim, pid: u32) {
    let Some(p) = sim.player(pid) else { return };
    let (zone, x, y, level) = (p.zone, p.x, p.y, p.level);
    let mut key: Option<String> = None;
    for q in &sim.quests {
        if q.min_level > level || q.min_level < level.saturating_sub(5) {
            continue;
        }
        if let Some(s) = p.quests.get(&q.key) {
            if s.status == 1 || s.status == 2 || s.status == 3 {
                continue;
            }
        }
        let g = sim.find_npc(&q.giver);
        let near = g.map(|g| g.zone == zone && dist(g.x, g.y, x, y) < 3.0).unwrap_or(false);
        if near {
            key = Some(q.key.clone());
            break;
        }
        if key.is_none() {
            key = Some(q.key.clone());
        }
    }
    if let Some(k) = key {
        let giver = match sim.quests.iter().find(|q| q.key == k) {
            Some(q) => q.giver.clone(),
            None => return,
        };
        let g = sim.find_npc(&giver).map(|g| (g.id, g.x, g.y, g.zone));
        if let Some((gid, gx, gy, gzone)) = g {
            if gzone == zone && dist(gx, gy, x, y) < 3.0 {
                sim.add_action(pid, Action::Interact(gid));
                sim.add_action(pid, Action::QuestAccept(k));
            } else {
                if let Some(pp) = sim.player_mut(pid) {
                    if let Some(br) = pp.bot.as_mut() {
                        (br.goal_x, br.goal_y, br.go, br.state) = (gx, gy, true, 3);
                    }
                }
            }
        }
    }
}
