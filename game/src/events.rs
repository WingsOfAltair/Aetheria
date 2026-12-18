//! Sim events: produced by the authoritative WorldSim, forwarded by the
//! server to every client, consumed by the client app for VFX/audio/UI.
//! Wire format: [u16 code][u32 a][u32 b][u32 c][f32 x][f32 y][s1 32][s2 32]

#[derive(Clone, Debug)]
pub enum SimEvent {
    Damage { src: u32, dst: u32, amount: u32, crit: bool, kind: u8 },
    Kill { mon: u32, key: String, killer: u32, gold: u32, xp: u32 },
    Loot { x: f32, y: f32, name: String, rarity: u32, count: u32 },
    BagDrop { id: u32, killer: u32, x: f32, y: f32 }, // a loot bag (kill pile / chest) exists
    /// A party loot-roll window opened: the kill pile went to NEED/GREED/OFFSPEC/PASS rolls.
    /// x/y = the pile's world position, so RMB can open the loot panel near it.
    LootOpen { id: u32, party: u32, name: String, slot: u8, rarity: u32, x: f32, y: f32 },
    /// A roll window resolved: the winner takes the item (nobody rolling leaves a pile).
    LootDone { id: u32, winner: u32, wname: String, name: String },
    LevelUp { id: u32, level: u32 },
    /// A chat line. `chan` = one of the lf_net CHAT_* constants; `target` is only
    /// set on CHAT_PRIVATE (the receiver's character name or account name).
    /// The channel rides the low byte of `c`, the target in s2.
    Chat { from: u32, text: String, chan: u8, target: String },
    System { text: String },
    Gm { text: String },
    QuestProg { id: u32, key: String, n: u32 },
    QuestReady { id: u32, key: String },
    QuestDone { id: u32, key: String, gold: u32, xp: u32 },
    Boss { phase: u8, x: f32, y: f32, name: String }, // 0 announce 1 spawn 2 enrage 3 die
    Craft { id: u32, name: String },
    Enchant { id: u32, ok: bool, lv: u32, destroyed: bool, name: String },
    Build { x: i32, y: i32, kind: u8, owner: u32 },
    BuildBreak { x: i32, y: i32 },
    Gather { x: i32, y: i32, pct: u8, name: String, done: bool },
    Death { id: u32 },
    Respawn { id: u32 },
    Heal { id: u32, amount: u32 },
    Ability { id: u32, slot: u8 },
    ItemUse { id: u32, name: String },
    Portal { id: u32, zone: u32 },
    Pickup { id: u32, name: String, count: u32, rarity: u32 },
    TradeOffer { a: u32, b: u32, item: String, gold: u32 },
    TradeDone { a: u32, b: u32 },
    AhList { owner: u32, name: String, count: u32, price: u32 },
    AhSold { owner: u32, name: String, count: u32, price: u32 },
    AhBid { listing: u32, price: u32, bidder: u32 },
    Join { id: u32, name: String, zone: u32 },
    Leave { id: u32 },
    SaveOk { id: u32 },
    NodeDepleted { x: i32, y: i32, zone: u32 },
    NodeRespawn { x: i32, y: i32, zone: u32 },
    Buff { id: u32, name: String, dur: f32 },
    Warn { id: u32, text: String }, // anti-cheat warning
}

pub const EV_DAMAGE: u16 = 1;
pub const EV_KILL: u16 = 2;
pub const EV_LOOT: u16 = 3;
pub const EV_LEVELUP: u16 = 4;
pub const EV_CHAT: u16 = 5;
pub const EV_SYSTEM: u16 = 6;
pub const EV_GM: u16 = 7;
pub const EV_QUESTPROG: u16 = 8;
pub const EV_QUESTREADY: u16 = 9;
pub const EV_QUESTDONE: u16 = 10;
pub const EV_BOSS: u16 = 11;
pub const EV_CRAFT: u16 = 12;
pub const EV_ENCHANT: u16 = 13;
pub const EV_BUILD: u16 = 14;
pub const EV_BUILD_BREAK: u16 = 15;
pub const EV_GATHER: u16 = 16;
pub const EV_DEATH: u16 = 17;
pub const EV_RESPAWN: u16 = 18;
pub const EV_HEAL: u16 = 19;
pub const EV_ABILITY: u16 = 20;
pub const EV_ITEMUSE: u16 = 21;
pub const EV_PORTAL: u16 = 22;
pub const EV_PICKUP: u16 = 23;
pub const EV_TRADEOFFER: u16 = 24;
pub const EV_TRADEDONE: u16 = 25;
pub const EV_AHLIST: u16 = 26;
pub const EV_AHSOLD: u16 = 27;
pub const EV_AHBID: u16 = 28;
pub const EV_JOIN: u16 = 29;
pub const EV_LEAVE: u16 = 30;
pub const EV_SAVE: u16 = 31;
pub const EV_NODEDEP: u16 = 32;
pub const EV_NODERESP: u16 = 33;
pub const EV_BUFF: u16 = 34;
pub const EV_WARN: u16 = 35;
pub const EV_BAGDROP: u16 = 36;
pub const EV_LOOTOPEN: u16 = 37;
pub const EV_LOOTDONE: u16 = 38;

impl SimEvent {
    pub fn encode(&self, out: &mut Vec<u8>) {
        let mut a: u32 = 0;
        let mut b: u32 = 0;
        let mut c: u32 = 0;
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let mut code = 0u16;
        let mut s1 = String::new();
        let mut s2 = String::new();
        match self {
            SimEvent::Damage { src, dst, amount, crit, kind } => {
                code = EV_DAMAGE;
                a = *src;
                b = *dst;
                c = *amount | if *crit { 1 << 31 } else { 0 };
                x = *kind as f32;
            }
            SimEvent::Kill { mon, key, killer, gold, xp } => {
                code = EV_KILL;
                a = *mon;
                b = *killer;
                c = *gold;
                x = *xp as f32;
                s1 = key.clone();
            }
            SimEvent::Loot { x: lx, y: ly, name, rarity, count } => {
                code = EV_LOOT;
                x = *lx;
                y = *ly;
                a = *rarity;
                b = *count;
                s1 = name.clone();
            }
            SimEvent::BagDrop { id, killer, x: bx, y: by } => {
                code = EV_BAGDROP;
                a = *id;
                b = *killer;
                x = *bx;
                y = *by;
            }
            SimEvent::LootOpen { id, party, name, slot, rarity, x: lx, y: ly } => {
                code = EV_LOOTOPEN;
                a = *id;
                b = lx.to_bits(); // the pile x rides b's bits
                c = *rarity | ((*slot as u32) << 8); // rarity + slot packed
                x = f32::from_bits(*party); // the party id rides x's bits
                y = *ly;
                s1 = name.clone();
            }
            SimEvent::LootDone { id, winner, wname, name } => {
                code = EV_LOOTDONE;
                a = *id;
                b = *winner;
                s1 = wname.clone();
                s2 = name.clone();
            }
            SimEvent::LevelUp { id, level } => { code = EV_LEVELUP; a = *id; b = *level; }
            SimEvent::Chat { from, text, chan, target } => {
                code = EV_CHAT;
                a = *from;
                c = *chan as u32;
                s1 = text.clone();
                s2 = target.clone();
            }
            SimEvent::System { text } => { code = EV_SYSTEM; s1 = text.clone(); }
            SimEvent::Gm { text } => { code = EV_GM; s1 = text.clone(); }
            SimEvent::QuestProg { id, key, n } => { code = EV_QUESTPROG; a = *id; b = *n; s1 = key.clone(); }
            SimEvent::QuestReady { id, key } => { code = EV_QUESTREADY; a = *id; s1 = key.clone(); }
            SimEvent::QuestDone { id, key, gold, xp } => { code = EV_QUESTDONE; a = *id; b = *gold; c = *xp; s1 = key.clone(); }
            SimEvent::Boss { phase, x: bx, y: by, name } => {
                code = EV_BOSS;
                a = *phase as u32;
                x = *bx;
                y = *by;
                s1 = name.clone();
            }
            SimEvent::Craft { id, name } => { code = EV_CRAFT; a = *id; s1 = name.clone(); }
            SimEvent::Enchant { id, ok, lv, destroyed, name } => {
                code = EV_ENCHANT;
                a = *id;
                b = *lv;
                c = if *ok { 1 } else { 0 } | if *destroyed { 2 } else { 0 };
                s1 = name.clone();
            }
            SimEvent::Build { x: bx, y: by, kind, owner } => {
                code = EV_BUILD;
                x = *bx as f32;
                y = *by as f32;
                a = *kind as u32;
                b = *owner;
            }
            SimEvent::BuildBreak { x: bx, y: by } => {
                code = EV_BUILD_BREAK;
                x = *bx as f32;
                y = *by as f32;
            }
            SimEvent::Gather { x: bx, y: by, pct, name, done } => {
                code = EV_GATHER;
                x = *bx as f32;
                y = *by as f32;
                a = *pct as u32;
                b = if *done { 1 } else { 0 };
                s1 = name.clone();
            }
            SimEvent::Death { id } => { code = EV_DEATH; a = *id; }
            SimEvent::Respawn { id } => { code = EV_RESPAWN; a = *id; }
            SimEvent::Heal { id, amount } => { code = EV_HEAL; a = *id; b = *amount; }
            SimEvent::Ability { id, slot } => { code = EV_ABILITY; a = *id; b = *slot as u32; }
            SimEvent::ItemUse { id, name } => { code = EV_ITEMUSE; a = *id; s1 = name.clone(); }
            SimEvent::Portal { id, zone } => { code = EV_PORTAL; a = *id; b = *zone; }
            SimEvent::Pickup { id, name, count, rarity } => {
                code = EV_PICKUP;
                a = *id;
                b = *count;
                c = *rarity;
                s1 = name.clone();
            }
            SimEvent::TradeOffer { a: ta, b: tb, item, gold } => {
                code = EV_TRADEOFFER;
                a = *ta;
                b = *tb;
                c = *gold;
                s1 = item.clone();
            }
            SimEvent::TradeDone { a: ta, b: tb } => { code = EV_TRADEDONE; a = *ta; b = *tb; }
            SimEvent::AhList { owner, name, count, price } => {
                code = EV_AHLIST;
                a = *owner;
                b = *count;
                c = *price;
                s1 = name.clone();
            }
            SimEvent::AhSold { owner, name, count, price } => {
                code = EV_AHSOLD;
                a = *owner;
                b = *count;
                c = *price;
                s1 = name.clone();
            }
            SimEvent::AhBid { listing, price, bidder } => {
                code = EV_AHBID;
                a = *listing;
                b = *price;
                c = *bidder;
            }
            SimEvent::Join { id, name, zone } => { code = EV_JOIN; a = *id; b = *zone; s1 = name.clone(); }
            SimEvent::Leave { id } => { code = EV_LEAVE; a = *id; }
            SimEvent::SaveOk { id } => { code = EV_SAVE; a = *id; }
            SimEvent::NodeDepleted { x: bx, y: by, zone } => {
                code = EV_NODEDEP;
                x = *bx as f32;
                y = *by as f32;
                a = *zone;
            }
            SimEvent::NodeRespawn { x: bx, y: by, zone } => {
                code = EV_NODERESP;
                x = *bx as f32;
                y = *by as f32;
                a = *zone;
            }
            SimEvent::Buff { id, name, dur } => { code = EV_BUFF; a = *id; x = *dur; s1 = name.clone(); }
            SimEvent::Warn { id, text } => { code = EV_WARN; a = *id; s1 = text.clone(); }
        }
        out.push((code & 0xFF) as u8);
        out.push((code >> 8) as u8);
        out.extend_from_slice(&a.to_le_bytes());
        out.extend_from_slice(&b.to_le_bytes());
        out.extend_from_slice(&c.to_le_bytes());
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&y.to_le_bytes());
        // fixed 32-byte string slots
        for slot in [&mut s1, &mut s2] {
            let b = slot.as_bytes();
            let take = b.len().min(32);
            out.extend_from_slice(&b[..take]);
            for _ in take..32 {
                out.push(0);
            }
        }
    }

    pub fn decode(b: &[u8]) -> Option<SimEvent> {
        // code(2) + a/b/c/x/y (20) + two 32-byte string slots (64) = 86 bytes
        if b.len() < 86 {
            return None;
        }
        let code = u16::from_le_bytes([b[0], b[1]]);
        let a = u32::from_le_bytes([b[2], b[3], b[4], b[5]]);
        let bb = u32::from_le_bytes([b[6], b[7], b[8], b[9]]);
        let c = u32::from_le_bytes([b[10], b[11], b[12], b[13]]);
        let x = f32::from_le_bytes([b[14], b[15], b[16], b[17]]);
        let y = f32::from_le_bytes([b[18], b[19], b[20], b[21]]);
        let s1 = read_str(&b[22..54]);
        let s2 = read_str(&b[54..86]);
        Some(match code {
            EV_DAMAGE => SimEvent::Damage { src: a, dst: bb, amount: c & 0x7FFFFFFF, crit: c >> 31 != 0, kind: x as u8 },
            EV_KILL => SimEvent::Kill { mon: a, key: s1, killer: bb, gold: c, xp: x as u32 },
            EV_LOOT => SimEvent::Loot { x, y, name: s1, rarity: a, count: bb },
            EV_BAGDROP => SimEvent::BagDrop { id: a, killer: bb, x, y },
            EV_LOOTOPEN => SimEvent::LootOpen { id: a, party: x.to_bits(), name: s1, slot: (c >> 8) as u8, rarity: c & 0xFF, x: f32::from_bits(bb), y },
            EV_LOOTDONE => SimEvent::LootDone { id: a, winner: bb, wname: s1, name: s2 },
            EV_LEVELUP => SimEvent::LevelUp { id: a, level: bb },
            EV_CHAT => SimEvent::Chat { from: a, text: s1, chan: (c & 0xFF) as u8, target: s2 },
            EV_SYSTEM => SimEvent::System { text: s1 },
            EV_GM => SimEvent::Gm { text: s1 },
            EV_QUESTPROG => SimEvent::QuestProg { id: a, key: s1, n: bb },
            EV_QUESTREADY => SimEvent::QuestReady { id: a, key: s1 },
            EV_QUESTDONE => SimEvent::QuestDone { id: a, key: s1, gold: bb, xp: c },
            EV_BOSS => SimEvent::Boss { phase: a as u8, x, y, name: s1 },
            EV_CRAFT => SimEvent::Craft { id: a, name: s1 },
            EV_ENCHANT => SimEvent::Enchant { id: a, ok: c & 1 == 1, destroyed: c & 2 == 2, lv: bb, name: s1 },
            EV_BUILD => SimEvent::Build { x: x as i32, y: y as i32, kind: a as u8, owner: bb },
            EV_BUILD_BREAK => SimEvent::BuildBreak { x: x as i32, y: y as i32 },
            EV_GATHER => SimEvent::Gather { x: x as i32, y: y as i32, pct: a as u8, name: s1, done: bb == 1 },
            EV_DEATH => SimEvent::Death { id: a },
            EV_RESPAWN => SimEvent::Respawn { id: a },
            EV_HEAL => SimEvent::Heal { id: a, amount: bb },
            EV_ABILITY => SimEvent::Ability { id: a, slot: bb as u8 },
            EV_ITEMUSE => SimEvent::ItemUse { id: a, name: s1 },
            EV_PORTAL => SimEvent::Portal { id: a, zone: bb },
            EV_PICKUP => SimEvent::Pickup { id: a, name: s1, count: bb, rarity: c },
            EV_TRADEOFFER => SimEvent::TradeOffer { a, b: bb, item: s1, gold: c },
            EV_TRADEDONE => SimEvent::TradeDone { a, b: bb },
            EV_AHLIST => SimEvent::AhList { owner: a, name: s1, count: bb, price: c },
            EV_AHSOLD => SimEvent::AhSold { owner: a, name: s1, count: bb, price: c },
            EV_AHBID => SimEvent::AhBid { listing: a, price: bb, bidder: c },
            EV_JOIN => SimEvent::Join { id: a, name: s1, zone: bb },
            EV_LEAVE => SimEvent::Leave { id: a },
            EV_SAVE => SimEvent::SaveOk { id: a },
            EV_NODEDEP => SimEvent::NodeDepleted { x: x as i32, y: y as i32, zone: a },
            EV_NODERESP => SimEvent::NodeRespawn { x: x as i32, y: y as i32, zone: a },
            EV_BUFF => SimEvent::Buff { id: a, name: s1, dur: x },
            EV_WARN => SimEvent::Warn { id: a, text: s1 },
            _ => SimEvent::System { text: format!("unknown event {}", code) },
        })
    }
}

fn read_str(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_wire_round_trip() {
        // payload = code(2) + a/b/c/x/y (20) + two 32-byte string slots (64) = 86
        let mut out = Vec::new();
        SimEvent::System { text: "hello".into() }.encode(&mut out);
        assert_eq!(out.len(), 86);
        match SimEvent::decode(&out) {
            Some(SimEvent::System { text }) => assert_eq!(text, "hello"),
            other => panic!("decode rejected an 86-byte payload: {other:?}"),
        }
    }

    #[test]
    fn chat_event_round_trip() {
        let mut out = Vec::new();
        SimEvent::Chat { from: 7, text: "hey".into(), chan: 4, target: "bob".into() }
            .encode(&mut out);
        match SimEvent::decode(&out) {
            Some(SimEvent::Chat { from, text, chan, target }) => {
                assert_eq!((from, text.as_str(), chan, target.as_str()), (7, "hey", 4, "bob"));
            }
            other => panic!("Chat decode: {other:?}"),
        }
    }

    #[test]
    fn loot_open_done_round_trip() {
        let mut out = Vec::new();
        SimEvent::LootOpen { id: 7, party: 42, name: "sword".into(), slot: 2, rarity: 3, x: 1.5, y: 2.5 }
            .encode(&mut out);
        match SimEvent::decode(&out) {
            Some(SimEvent::LootOpen { id, party, name, slot, rarity, x, y }) => {
                assert_eq!((id, party, name.as_str(), slot, rarity), (7, 42, "sword", 2, 3));
                assert_eq!((x, y), (1.5, 2.5));
            }
            other => panic!("LootOpen decode: {other:?}"),
        }
        let mut out = Vec::new();
        SimEvent::LootDone { id: 7, winner: 9, wname: "qqw".into(), name: "sword".into() }
            .encode(&mut out);
        match SimEvent::decode(&out) {
            Some(SimEvent::LootDone { id, winner, wname, name }) => {
                assert_eq!((id, winner, wname.as_str(), name.as_str()), (7, 9, "qqw", "sword"));
            }
            other => panic!("LootDone decode: {other:?}"),
        }
    }
}
