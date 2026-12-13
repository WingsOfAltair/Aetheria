//! Economy: broker shop, POWER-UP STORE (premium cash items that can also be
//! used / sold at merchants / auctions / traded), enchanting (KO glow),
//! crafting, building, equipment, player-shop (merchant) + auction house.

use lf_rpg::*;
use crate::events::SimEvent;
use crate::sim::{Action, Player, WorldSim, Building, Listing, tier_perks};

// ---------------------------------------------------------------------------
// POWER-UP STORE stock (premium "cash" items)
// Every item here is a real Item — usable in-world AND sellable at the
// player merchant, auction house, or in direct trades.
// (key, price, min player level to buy)
// ---------------------------------------------------------------------------
pub const POWER_STOCK: &[(&str, u32, u32)] = &[
    ("potion_hp2", 14, 1),
    ("potion_mp2", 14, 1),
    ("elixir", 70, 1),
    ("enchant_crystal", 18, 1),
    ("gem", 6, 1),
    ("ring_hp", 30, 5),
    ("amulet_atk", 30, 5),
    ("pendant_mp", 28, 5),
    ("charm_crit", 36, 10),
    ("sword_iron", 22, 5),
    ("dagger_steel", 20, 5),
    ("bow_hunt", 24, 5),
    ("staff_arcane", 25, 5),
    ("mail_iron", 44, 10),
    ("mail_scale", 48, 10),
    ("robe_arcane", 49, 10),
    ("sword_runed", 72, 25),
    ("dagger_shadow", 68, 25),
    ("bow_wind", 70, 25),
    ("plate_runed", 120, 30),
    ("sword_dragon", 340, 40),
    ("armor_dragon", 380, 40),
];

/// combined shop index space used by Action::ShopBuy:
/// 0..SHOP_STOCK.len() = Broker Fen, then POWER_STOCK after that
pub fn shop_index_space() -> usize {
    SHOP_STOCK.len() + POWER_STOCK.len()
}

pub fn do_shop_buy(sim: &mut WorldSim, p: &mut Player, i: u32) {
    let i = i as usize;
    if i < SHOP_STOCK.len() {
        // ---- Broker Fen (gold shop)
        let (key, price) = SHOP_STOCK[i];
        if p.gold < price {
            sim.ev(SimEvent::System { text: "Not enough gold.".into() });
            return;
        }
        let mut it = item(key);
        if WorldSim::give_item(p, &it) {
            p.gold -= price;
            sim.ev(SimEvent::ItemUse { id: p.id, name: format!("bought {}", it.name) });
        }
    } else if i < SHOP_STOCK.len() + POWER_STOCK.len() {
        // ---- POWER-UP STORE (premium; tier discount)
        let pi = i - SHOP_STOCK.len();
        let (key, base, min_lvl) = POWER_STOCK[pi];
        if p.level < min_lvl {
            sim.ev(SimEvent::System { text: format!("Requires level {}.", min_lvl) });
            return;
        }
        let price = ((base as f32) * (1.0 - tier_perks(p.tier).power_disc)).round() as u32;
        if p.gold < price {
            sim.ev(SimEvent::System { text: format!("Needs {}g (power store).", price) });
            return;
        }
        let mut it = item(key);
        if WorldSim::give_item(p, &it) {
            p.gold -= price;
            sim.ev(SimEvent::ItemUse { id: p.id, name: format!("[POWER] bought {}", it.name) });
        }
    }
}

pub fn do_shop_sell(sim: &mut WorldSim, p: &mut Player, s: u8) {
    let s = s as usize;
    if s >= p.inv.len() {
        return;
    }
    let it = p.inv[s].clone();
    if it.kind == ItemKind::Material {
        // broker buys materials at 50%
        let (sell, _) = shop_prices(&it);
        let pay = sell;
        p.gold += pay;
        p.inv[s].count -= 1;
        if p.inv[s].count == 0 {
            p.inv.swap_remove(s);
        }
        sim.ev(SimEvent::System { text: format!("Sold {} for {}g.", it.name, pay) });
    }
}

// ---------------------------------------------------------------------------
// Equipment
// ---------------------------------------------------------------------------
pub fn do_equip(sim: &mut WorldSim, p: &mut Player, s: u8) {
    let s = s as usize;
    if s >= p.inv.len() {
        return;
    }
    let slot = match p.inv[s].slot {
        Some(sl) => sl,
        None => return, // materials/potions can't be equipped
    };
    let idx = match slot {
        Slot::Weapon => 0,
        Slot::Armor => 1,
        Slot::Trinket => 2,
    };
    let new = p.inv.swap_remove(s);
    let old = p.eq[idx].replace(new);
    if let Some(old) = old {
        p.inv.push(old);
    }
    sim.refresh_stats(p.id);
}

pub fn do_move_item(_sim: &mut WorldSim, p: &mut Player, a: u8, b: u8) {
    let (a, b) = (a as usize, b as usize);
    if a >= p.inv.len() || b >= p.inv.len() || a == b {
        return;
    }
    p.inv.swap(a, b);
}

// ---------------------------------------------------------------------------
// Crafting
// ---------------------------------------------------------------------------
pub fn do_craft(sim: &mut WorldSim, p: &mut Player, i: u32) {
    let i = i as usize;
    if i >= RECIPES.len() {
        return;
    }
    let r = &RECIPES[i];
    if !can_craft(&p.inv, r, p.level) {
        sim.ev(SimEvent::System { text: "Missing materials or level.".into() });
        return;
    }
    let out = match apply_craft(&mut p.inv, r) {
        Some(o) => o,
        None => return,
    };
    let name = out.name.clone();
    let mut out = out;
    if WorldSim::give_item(p, &out) {
        sim.ev(SimEvent::Craft { id: p.id, name });
    } else {
        // inv full — put back is complex; drop on ground at feet instead
        sim.ground.push(crate::sim::GroundItem {
            x: p.x,
            y: p.y,
            item: out,
            zone: p.zone,
            ttl: crate::sim::GROUND_TTL,
        });
        sim.ev(SimEvent::System { text: "Inventory full — item dropped.".into() });
    }
}

// ---------------------------------------------------------------------------
// Building
// ---------------------------------------------------------------------------
pub fn do_build(sim: &mut WorldSim, p: &mut Player, k: u8, x: i32, y: i32) {
    let k = k as usize;
    if k >= BUILDS.len() {
        return;
    }
    let b = &BUILDS[k];
    // must be in range of own feet (6 tiles) and on a buildable tile
    let dx = (x as f32 + 0.5) - p.x;
    let dy = (y as f32 + 0.5) - p.y;
    if (dx * dx + dy * dy).sqrt() > 6.0 {
        sim.ev(SimEvent::System { text: "Too far to build.".into() });
        return;
    }
    let map = &sim.zones[p.zone as usize];
    if map.solid_at(x, y) || !lf_world::buildable(map, x, y) {
        sim.ev(SimEvent::System { text: "Cannot build there.".into() });
        return;
    }
    if let Some(_) = sim.building_at(p.zone, x, y) {
        sim.ev(SimEvent::System { text: "Tile occupied.".into() });
        return;
    }
    // pay
    for (key, n) in b.cost {
        let have: u32 = p.inv.iter().filter(|i| i.key == *key).map(|i| i.count).sum();
        if have < *n {
            sim.ev(SimEvent::System { text: format!("Need {} x {}.", n, item(key).name) });
            return;
        }
    }
    for (key, n) in b.cost {
        let mut need = *n;
        let mut i = 0;
        while i < p.inv.len() && need > 0 {
            if p.inv[i].key == *key {
                let take = need.min(p.inv[i].count);
                p.inv[i].count -= take;
                need -= take;
                if p.inv[i].count == 0 {
                    p.inv.swap_remove(i);
                } else {
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
    }
    // place (solid ones modify the zone)
    if b.solid {
        if let Some(ix) = sim.zones[p.zone as usize].idx(x, y) {
            sim.zones[p.zone as usize].solid[ix] = 1;
        }
    }
    sim.buildings.push(Building {
        zone: p.zone,
        x,
        y,
        kind: b.kind,
        hp: b.hp,
        ttl: b.ttl,
        owner: p.id,
        solid: b.solid,
    });
    sim.ev(SimEvent::Build { x, y, kind: k as u8, owner: p.id });
}

// ---------------------------------------------------------------------------
// Enchant (Knight-Online style +N glow)
// slot: 0..19 inventory slot, 20..22 equipment slot
// ---------------------------------------------------------------------------
pub fn do_enchant(sim: &mut WorldSim, p: &mut Player, s: u8) {
    let s = s as usize;
    let eq_idx = if s >= 20 { Some(s - 20) } else { None };
    // validate through shared borrows only
    let (kind_ok, at_max, ench_now) = match eq_idx {
        None => match p.inv.get(s) {
            Some(it) => (it.kind == ItemKind::Weapon || it.kind == ItemKind::Armor, it.enchant >= ENCHANT_MAX, it.enchant),
            None => return,
        },
        Some(e) => {
            if e > 2 {
                return;
            }
            match p.eq[e].as_ref() {
                Some(it) => (it.kind == ItemKind::Weapon || it.kind == ItemKind::Armor, it.enchant >= ENCHANT_MAX, it.enchant),
                None => return,
            }
        }
    };
    if !kind_ok {
        return;
    }
    if at_max {
        sim.ev(SimEvent::System { text: "Enchantment is at max (+10).".into() });
        return;
    }
    let to = ench_now + 1;
    let gold = enchant_gold(to);
    let crystals = enchant_crystals(to);
    if p.gold < gold {
        sim.ev(SimEvent::System { text: format!("Enchanting to +{} costs {}g.", to, gold) });
        return;
    }
    let have: u32 = p.inv.iter().filter(|i| i.key == "enchant_crystal").map(|i| i.count).sum();
    if have < crystals {
        sim.ev(SimEvent::System { text: format!("Need {} crystals.", crystals) });
        return;
    }
    // pay
    p.gold -= gold;
    let mut need = crystals;
    let mut i = 0;
    while i < p.inv.len() && need > 0 {
        if p.inv[i].key == "enchant_crystal" {
            let take = need.min(p.inv[i].count);
            p.inv[i].count -= take;
            need -= take;
            if p.inv[i].count == 0 {
                p.inv.swap_remove(i);
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    let chance = enchant_chance(to);
    let name = match eq_idx {
        None => p.inv.get(s).map(|it| it.name.clone()).unwrap_or_default(),
        Some(e) => p.eq[e].as_ref().map(|it| it.name.clone()).unwrap_or_default(),
    };
    let ok = sim.rng.f32() < chance;
    let destroyed = !ok && sim.rng.f32() < 0.25 && to >= 7;
    let set_ench = |it: &mut Item, v: u32| {
        it.enchant = v;
    };
    if ok {
        match eq_idx {
            None => {
                if let Some(it) = p.inv.get_mut(s) {
                    set_ench(it, to);
                }
            }
            Some(e) => {
                if let Some(it) = p.eq[e].as_mut() {
                    set_ench(it, to);
                }
            }
        }
        sim.ev(SimEvent::Enchant { id: p.id, ok: true, lv: to, destroyed: false, name });
    } else if destroyed {
        match eq_idx {
            None => {
                if let Some(it) = p.inv.get_mut(s) {
                    set_ench(it, 0);
                }
            }
            Some(e) => {
                if let Some(it) = p.eq[e].as_mut() {
                    set_ench(it, 0);
                }
            }
        }
        sim.ev(SimEvent::Enchant { id: p.id, ok: false, lv: 0, destroyed: true, name });
    } else {
        let fail = enchant_fail(to);
        sim.ev(SimEvent::Enchant { id: p.id, ok: false, lv: ench_now, destroyed: false, name: format!("{} — {}", name, fail) });
    }
    sim.refresh_stats(p.id);
}

// ---------------------------------------------------------------------------
// Storage chest (built)
// ---------------------------------------------------------------------------
pub fn do_chest_store(sim: &mut WorldSim, p: &mut Player, s: u8) {
    let s = s as usize;
    if s >= p.inv.len() {
        return;
    }
    // must be standing by own chest
    if !sim.buildings.iter().any(|b| b.kind == BuildKind::Chest && b.owner == p.id && b.zone == p.zone && dist_xy(b.x as f32 + 0.5, b.y as f32 + 0.5, p.x, p.y) < 2.0) {
        sim.ev(SimEvent::System { text: "No chest here.".into() });
        return;
    }
    let it = p.inv.swap_remove(s);
    p.chest.push(it);
}

pub fn do_chest_take(sim: &mut WorldSim, p: &mut Player, s: u8) {
    let s = s as usize;
    if s >= p.chest.len() {
        return;
    }
    let it = p.chest.swap_remove(s);
    let mut it = it;
    if WorldSim::give_item(p, &it) {
        // ok
    } else {
        p.chest.push(it);
        sim.ev(SimEvent::System { text: "Inventory full.".into() });
    }
}

fn dist_xy(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = ax - bx;
    let dy = ay - by;
    (dx * dx + dy * dy).sqrt()
}

// ---------------------------------------------------------------------------
// Direct player trade
// ---------------------------------------------------------------------------
pub fn do_trade_req(sim: &mut WorldSim, p: &mut Player, pid: u32) {
    if pid == p.id {
        return;
    }
    let Some(peer) = sim.player(pid) else { return };
    if peer.zone != p.zone || dist_xy(peer.x, peer.y, p.x, p.y) > TRADE_RANGE {
        sim.ev(SimEvent::System { text: "Player out of trade range.".into() });
        return;
    }
    p.trade = Some(crate::sim::TradeState {
        peer: pid,
        item_slot: -1,
        item_cnt: 0,
        gold: 0,
        ready: false,
        t: 30.0,
    });
    sim.ev(SimEvent::TradeOffer { a: p.id, b: pid, item: "wants to trade".into(), gold: 0 });
}

pub fn do_trade_offer(sim: &mut WorldSim, p: &mut Player, s: u8, c: u32, g: u32) {
    let Some(tr) = p.trade.as_mut() else { return };
    // validate
    let cnt = if s < 255 {
        let si = s as usize;
        if si >= p.inv.len() {
            return;
        }
        c.min(p.inv[si].count).max(1)
    } else {
        0
    };
    let g = g.min(p.gold);
    tr.item_slot = if cnt > 0 { s as i8 } else { -1 };
    tr.item_cnt = cnt;
    tr.gold = g;
    tr.ready = false;
    let iname = if cnt > 0 { format!("{} x{}", p.inv[s as usize].name, cnt) } else { String::new() };
    sim.ev(SimEvent::TradeOffer { a: p.id, b: tr.peer, item: iname, gold: g });
}

pub fn do_trade_confirm(sim: &mut WorldSim, p: &mut Player) {
    let Some(tr) = p.trade.as_ref().cloned() else { return };
    let Some(peer) = sim.player(tr.peer) else {
        p.trade = None;
        return;
    };
    let peer_tr = peer.trade.as_ref().cloned();
    let pt = match peer_tr {
        Some(t) if t.peer == p.id && t.ready => t,
        _ => {
            if let Some(mut tr) = p.trade.as_mut() {
                tr.ready = true; // i'm ready, waiting
            }
            return;
        }
    };
    // both ready: settle atomically
    let a = p.id;
    let b = tr.peer;
    let (a_off, b_off) = (tr, pt);
    // validate ownership/amounts again
    let Some(pa) = sim.player(a) else { return };
    let Some(pb) = sim.player(b) else { return };
    let ok_a = a_off.item_cnt == 0 || (a_off.item_slot >= 0 && (a_off.item_slot as usize) < pa.inv.len() && pa.inv[a_off.item_slot as usize].count >= a_off.item_cnt) && pa.gold >= a_off.gold;
    let ok_b = b_off.item_cnt == 0 || (b_off.item_slot >= 0 && (b_off.item_slot as usize) < pb.inv.len() && pb.inv[b_off.item_slot as usize].count >= b_off.item_cnt) && pb.gold >= b_off.gold;
    if !ok_a || !ok_b {
        sim.ev(SimEvent::System { text: "Trade invalid — offer changed.".into() });
        return;
    }
    // pull the items to hand over while no player is mutably borrowed
    let item_a_gets = (b_off.item_cnt > 0 && b_off.item_slot >= 0)
        .then(|| pa_inv_item(sim, b, b_off.item_slot as usize))
        .filter(|it| !it.key.is_empty());
    let item_b_gets = (a_off.item_cnt > 0 && a_off.item_slot >= 0)
        .then(|| pa_inv_item(sim, a, a_off.item_slot as usize))
        .filter(|it| !it.key.is_empty());
    // settle
    {
        let pa = sim.player_mut(a).unwrap();
        if a_off.item_cnt > 0 && a_off.item_slot >= 0 {
            let si = a_off.item_slot as usize;
            pa.inv[si].count -= a_off.item_cnt;
            if pa.inv[si].count == 0 {
                pa.inv.swap_remove(si);
            }
        }
        pa.gold -= a_off.gold;
        if let Some(it) = &item_a_gets {
            WorldSim::give_item(pa, it);
        }
        pa.gold += b_off.gold;
        pa.trade = None;
    }
    {
        let pb = sim.player_mut(b).unwrap();
        if b_off.item_cnt > 0 && b_off.item_slot >= 0 {
            let si = b_off.item_slot as usize;
            pb.inv[si].count -= b_off.item_cnt;
            if pb.inv[si].count == 0 {
                pb.inv.swap_remove(si);
            }
        }
        pb.gold -= b_off.gold;
        if let Some(it) = &item_b_gets {
            WorldSim::give_item(pb, it);
        }
        pb.gold += a_off.gold;
        pb.trade = None;
    }
    sim.ev(SimEvent::TradeDone { a, b });
}

fn pa_inv_item(sim: &WorldSim, pid: u32, slot: usize) -> Item {
    sim.player(pid).and_then(|p| p.inv.get(slot)).cloned().unwrap_or_else(|| Item {
        key: String::new(),
        name: String::new(),
        kind: ItemKind::Material,
        slot: None,
        rarity: 0,
        count: 0,
        atk: 0.0,
        def: 0.0,
        hp: 0.0,
        mp: 0.0,
        spd: 0.0,
        crit: 0.0,
        dodge: 0.0,
        heal: 0.0,
        mana: 0.0,
        enchant: 0,
        val: 0,
    })
}

pub fn do_trade_cancel(_sim: &mut WorldSim, p: &mut Player) {
    p.trade = None;
}

// ---------------------------------------------------------------------------
// Player shop (merchant) — list your items for other players
// ---------------------------------------------------------------------------
pub fn do_merchant_list(sim: &mut WorldSim, p: &mut Player, s: u8, c: u32, price: u32) {
    let s = s as usize;
    if s >= p.inv.len() {
        return;
    }
    let max = tier_perks(p.tier).merchant_max;
    let mine: Vec<u32> = sim.merchant.iter().filter(|l| l.owner == p.id).map(|l| l.id).collect();
    if mine.len() >= max {
        sim.ev(SimEvent::System { text: format!("Merchant box full ({}).", max) });
        return;
    }
    let cnt = c.min(p.inv[s].count).max(1);
    let price = price.max(1);
    let it = p.inv[s].clone();
    // remove from inv
    p.inv[s].count -= cnt;
    if p.inv[s].count == 0 {
        p.inv.swap_remove(s);
    }
    let mut it = it;
    it.count = cnt;
    let id = sim.next_id;
    sim.next_id += 1;
    sim.merchant.push(Listing {
        id,
        kind: 1,
        owner: p.id,
        item: it.clone(),
        price,
        bid: 0,
        bidder: 0,
        t: AH_DURATION * 2.0,
    });
    sim.ev(SimEvent::AhList { owner: p.id, name: it.name.clone(), count: cnt, price });
    let _ = Action::MerchantList(0, 0, 0); // (no-op, keeps Action import honest)
}

pub fn do_merchant_buy(sim: &mut WorldSim, p: &mut Player, listing_id: u32) {
    let li = sim.merchant.iter().position(|l| l.id == listing_id);
    let Some(li) = li else { return };
    let l = sim.merchant[li].clone();
    if l.owner == p.id {
        return;
    }
    if p.gold < l.price {
        sim.ev(SimEvent::System { text: "Not enough gold.".into() });
        return;
    }
    let mut it = l.item.clone();
    if WorldSim::give_item(p, &it) {
        p.gold -= l.price;
        if let Some(o) = sim.player_mut(l.owner) {
            o.gold += l.price;
        }
        sim.merchant.swap_remove(li);
        sim.ev(SimEvent::AhSold { owner: l.owner, name: l.item.name.clone(), count: l.item.count, price: l.price });
    }
}

pub fn do_merchant_delist(sim: &mut WorldSim, p: &mut Player, listing_id: u32) {
    if let Some(li) = sim.merchant.iter().position(|l| l.id == listing_id && l.owner == p.id) {
        let l = sim.merchant[li].clone();
        sim.merchant.swap_remove(li);
        let mut it = l.item.clone();
        WorldSim::give_item(p, &it);
    }
}

// ---------------------------------------------------------------------------
// Auction house
// ---------------------------------------------------------------------------
pub fn do_ah_list(sim: &mut WorldSim, p: &mut Player, s: u8, c: u32, price: u32) {
    let s = s as usize;
    if s >= p.inv.len() {
        return;
    }
    if sim.auction.len() >= AH_BOX * MAX_PLAYERS_AH() {
        return;
    }
    let cnt = c.min(p.inv[s].count).max(1);
    let price = price.max(1);
    let it = p.inv[s].clone();
    p.inv[s].count -= cnt;
    if p.inv[s].count == 0 {
        p.inv.swap_remove(s);
    }
    let mut it = it;
    it.count = cnt;
    let id = sim.next_id;
    sim.next_id += 1;
    sim.auction.push(Listing {
        id,
        kind: 0,
        owner: p.id,
        item: it.clone(),
        price,
        bid: 0,
        bidder: 0,
        t: AH_DURATION,
    });
    sim.ev(SimEvent::AhList { owner: p.id, name: it.name.clone(), count: cnt, price });
}

pub fn do_ah_bid(sim: &mut WorldSim, p: &mut Player, listing_id: u32, price: u32) {
    let li = sim.auction.iter().position(|l| l.id == listing_id);
    let Some(li) = li else { return };
    let l = sim.auction[li].clone();
    if l.owner == p.id {
        return;
    }
    let min = bid_increment(l.bid.max(l.price / 5));
    if price < min {
        sim.ev(SimEvent::System { text: format!("Min bid: {}g", min) });
        return;
    }
    if p.gold < price {
        sim.ev(SimEvent::System { text: "Not enough gold.".into() });
        return;
    }
    // refund old bidder
    if l.bidder != 0 {
        if let Some(old) = sim.player_mut(l.bidder) {
            old.gold += l.bid;
        }
    }
    if let Some(l) = sim.auction.get_mut(li) {
        l.bid = price;
        l.bidder = p.id;
    }
    sim.ev(SimEvent::AhBid { listing: listing_id, price, bidder: p.id });
}

pub fn do_ah_buy(sim: &mut WorldSim, p: &mut Player, listing_id: u32, price: u32) {
    let li = sim.auction.iter().position(|l| l.id == listing_id);
    let Some(li) = li else { return };
    let l = sim.auction[li].clone();
    if l.owner == p.id {
        return;
    }
    let eff = if l.bidder == p.id { l.bid } else { price.max(l.price) };
    if p.gold < eff {
        sim.ev(SimEvent::System { text: "Not enough gold.".into() });
        return;
    }
    // refund other bidders
    if l.bidder != 0 && l.bidder != p.id {
        if let Some(old) = sim.player_mut(l.bidder) {
            old.gold += l.bid;
        }
    }
    // seller fee — discounted by seller's tier
    let seller = sim.player(l.owner).map(|o| o.tier).unwrap_or(0);
    let fee = ((ah_fee(eff) as f32) * (1.0 - tier_perks(seller).ah_fee_disc)).round() as u32;
    let mut it = l.item.clone();
    if WorldSim::give_item(p, &it) {
        p.gold -= eff;
        if let Some(o) = sim.player_mut(l.owner) {
            o.gold += eff - fee;
        }
        sim.auction.swap_remove(li);
        sim.ev(SimEvent::AhSold { owner: l.owner, name: l.item.name.clone(), count: l.item.count, price: eff });
    }
}

pub fn do_ah_cancel(sim: &mut WorldSim, p: &mut Player, listing_id: u32) {
    if let Some(li) = sim.auction.iter().position(|l| l.id == listing_id && l.owner == p.id) {
        let l = sim.auction[li].clone();
        if l.bidder != 0 {
            if let Some(old) = sim.player_mut(l.bidder) {
                old.gold += l.bid;
            }
        }
        sim.auction.swap_remove(li);
        let mut it = l.item.clone();
        WorldSim::give_item(p, &it);
    }
}

fn MAX_PLAYERS_AH() -> usize {
    4
}

/// premium tier purchase (demo cash → gold). Real-money billing hook lives
/// in the server's account layer; this is the in-world effect.
pub fn do_tier_buy(sim: &mut WorldSim, p: &mut Player, tier: u32) {
    let tier = tier.min(3);
    if tier <= p.tier {
        sim.ev(SimEvent::System { text: "You already have a higher or equal tier.".into() });
        return;
    }
    let price = crate::sim::tier_price(tier);
    if p.gold < price {
        sim.ev(SimEvent::System { text: format!("Tier {} costs {}g.", tier_perks(tier).name, price) });
        return;
    }
    p.gold -= price;
    p.tier = tier;
    let perks = tier_perks(tier);
    sim.ev(SimEvent::System {
        text: format!(
            "Welcome to {}! XP x{} · Gold x{} · {} inv · {} quest slots · -{}% AH fee · {}% off power store.",
            perks.name,
            perks.xp_rate,
            perks.gold_rate,
            perks.inv_size,
            perks.quest_cap,
            (perks.ah_fee_disc * 100.0) as u32,
            (perks.power_disc * 100.0) as u32
        ),
    });
}
