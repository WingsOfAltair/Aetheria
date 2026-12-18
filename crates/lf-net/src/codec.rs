//! ============================================================================
//! LUMENFORGE ENGINE — lf-net
//! Binary wire protocol (little-endian) shared by server & clients.
//! Frame: [u16 msg_id][u16 payload_len][payload bytes]
//! ============================================================================

// ---------------------------------------------------------------------------
// Message ids
// ---------------------------------------------------------------------------
pub const M_HELLO: u16 = 1; // c->s
pub const M_MOVE: u16 = 2; // c->s
pub const M_ATTACK: u16 = 3; // c->s
pub const M_ABILITY: u16 = 4; // c->s
pub const M_ITEM_USE: u16 = 5; // c->s
pub const M_INTERACT: u16 = 6; // c->s
pub const M_CRAFT: u16 = 7; // c->s
pub const M_BUILD: u16 = 8; // c->s
pub const M_ENCHANT: u16 = 9; // c->s
pub const M_SHOP_BUY: u16 = 10; // c->s
pub const M_SHOP_SELL: u16 = 11; // c->s
pub const M_TRADE_REQ: u16 = 12; // c->s
pub const M_TRADE_OFFER: u16 = 13; // c->s
pub const M_TRADE_CONFIRM: u16 = 14; // c->s
pub const M_TRADE_CANCEL: u16 = 15; // c->s
pub const M_MERCHANT_LIST: u16 = 16; // c->s
pub const M_MERCHANT_DELIST: u16 = 17; // c->s
pub const M_AH_LIST: u16 = 18; // c->s
pub const M_AH_BID: u16 = 19; // c->s
pub const M_AH_BUY: u16 = 20; // c->s
pub const M_AH_CANCEL: u16 = 21; // c->s
pub const M_QUEST_ACCEPT: u16 = 22; // c->s
pub const M_QUEST_ABANDON: u16 = 23; // c->s
pub const M_PARTY_INVITE: u16 = 24; // c->s
pub const M_PARTY_LEAVE: u16 = 25; // c->s
pub const M_CHAT: u16 = 26; // c->s
pub const M_EQUIP: u16 = 27; // c->s (equip/unequip inv slot)
pub const M_MOVE_ITEM: u16 = 28; // c->s (reorder inventory)
pub const M_GM_SPAWN_BOT: u16 = 29; // c->s (GM only)
pub const M_GM_KICK_BOT: u16 = 30; // c->s
pub const M_GM_TELEPORT: u16 = 31; // c->s
pub const M_PING: u16 = 32; // c->s
pub const M_SAVE_REQ: u16 = 33; // c->s (at save camp)
pub const M_EDIT_TILE: u16 = 34; // c->s (level editor: GM)
pub const M_EDIT_NODE: u16 = 35;
pub const M_EDIT_CAMP: u16 = 36;
pub const M_EDIT_PORTAL: u16 = 37;
pub const M_SAVE_LEVEL: u16 = 38;
pub const M_RESET_LEVEL: u16 = 39;
pub const M_CREA_REQ: u16 = 40; // c->s (character creation request)
pub const M_CREA_SEL: u16 = 41; // c->s (character selection request)
pub const M_CREA_DONE: u16 = 42; // s->c (character creation complete)
pub const M_CREA_LIST: u16 = 43; // s->c (list of saved characters)
pub const M_CREA_DEL: u16 = 44; // c->s (delete a saved character; replies M_CREA_LIST)
pub const M_LOGIN: u16 = 45; // c->s (account sign-in: u8 sub, user strf(24), pass strf(32))
pub const M_REGISTER: u16 = 46; // c->s (account sign-up: + confirm strf(32))
pub const M_AUTH_RESULT: u16 = 47; // s->c (u8 sub, u8 ok, u8 code, user strf(24), msg strf(48))
pub const M_LOGOUT: u16 = 48; // c->s (u8 sub: 0 = drop the socket's account;
                              // 1 = world log-out — save + drop the character
                              // back to selection, keep the account, reply
                              // M_CREA_LIST)
pub const M_CREA_ERR: u16 = 49; // s->c (creation request rejected: reason strf(64))
pub const M_MOUNT: u16 = 50; // c->s (u8 mount id: 0 = dismount, 1.. = MOUNTS id)
pub const M_RUN: u16 = 51; // c->s (u8 0/1: run toggle — doubles walking speed on
                           // foot; while ridden it switches the mount's gait)
pub const M_LOOT: u16 = 52; // c->s (collect nearby ground drops; empty payload)
pub const M_LOOT_BAG: u16 = 53; // c->s (take one treasure bag's whole pile; u32 bag id)
pub const M_PARTY_REQ: u16 = 54; // c->s (u32 target: "let me into your party")
pub const M_PARTY_RES: u16 = 55; // c->s (u32 who, u8 ok: the anchor answers a request)
pub const M_PARTY_INV_RES: u16 = 56; // c->s (u32 inviter, u8 ok: the invitee answers)
pub const M_LOOT_ROLL: u16 = 57; // c->s (u32 roll id, u8 rule: 0 NEED 1 GREED 2 OFFSPEC 3 PASS)
pub const M_PARTY_KICK: u16 = 58; // c->s (u32 pid: the leader drops a member from the party)
pub const M_FRIEND_ADD: u16 = 59; // c->s (u32 target pid: add that player to your friend list)
pub const M_FRIEND_DEL: u16 = 60; // c->s (strf(24) account: remove one friend)
pub const M_BLOCK_ADD: u16 = 61; // c->s (u32 target pid: block that player's account)
pub const M_BLOCK_DEL: u16 = 62; // c->s (strf(24) account: unblock)
pub const M_SOCIAL_REQ: u16 = 63; // c->s (empty: re-request the social snapshot)
pub const M_FRIEND_ADD_NAME: u16 = 65; // c->s (strf(32) character name: add that character's owning account to your friend list — online or offline, any distance. 64 = the server's internal M_DISCONNECT)

// ---------------------------------------------------------------------------
// Chat channels (M_CHAT payload header byte + SimEvent::Chat)
// ---------------------------------------------------------------------------
pub const CHAT_GENERAL: u8 = 0; // zone chat: everyone in the sender's zone
pub const CHAT_PARTY: u8 = 1; // party members
pub const CHAT_GLOBAL: u8 = 2; // everyone online on the server
pub const CHAT_FRIENDS: u8 = 3; // all online friends of the sender
pub const CHAT_PRIVATE: u8 = 4; // one user: live when their character is online,
// otherwise stored as a PM and delivered on login

// Auth result codes carried in M_AUTH_RESULT (code field, ok=0 failures).
pub const AUTH_OK: u8 = 0; // signed in
pub const AUTH_TAKEN: u8 = 1; // register: account name already taken
pub const AUTH_NO_ACCOUNT: u8 = 2; // login: no such account
pub const AUTH_BAD_PASSWORD: u8 = 3; // login: wrong password
pub const AUTH_PASSWORD_SHORT: u8 = 4; // password under 4 chars
pub const AUTH_CONFIRM_MISMATCH: u8 = 5; // register: confirm != password
pub const AUTH_BAD_NAME: u8 = 6; // username 3..=20 chars, [A-Za-z0-9-_]
pub const AUTH_NO_DB: u8 = 7; // server persistence off

pub const M_WELCOME: u16 = 100; // s->c (full state blob)
pub const M_ENT_SPAWN: u16 = 101;
pub const M_ENT_DEL: u16 = 102;
pub const M_ENT_UPD: u16 = 103;
pub const M_EVT: u16 = 104;
pub const M_FULL: u16 = 105;
pub const M_KICK: u16 = 106;
pub const M_PONG: u16 = 107;
pub const M_PARTY_STATE: u16 = 108; // s->c (u16 n entries; per player: target, party id,
                                    // invite anchor, members, requests, invites)
pub const M_SOCIAL_STATE: u16 = 109; // s->c (u16 nfriends; per friend: strf(24) account,
                                     // u8 online, strf(32) char name; u16 nblocks;
                                     // per block: strf(24) account, strf(32) char name)

// ---------------------------------------------------------------------------
// Entity kinds (network)
// ---------------------------------------------------------------------------
pub const E_PLAYER: u8 = 0;
pub const E_MONSTER: u8 = 1;
pub const E_ITEM: u8 = 2; // ground item
pub const E_NODE: u8 = 3; // resource node
pub const E_PROJ: u8 = 4;
pub const E_BUILD: u8 = 5; // player-built structure
pub const E_NPC: u8 = 6; // town NPC

// ---------------------------------------------------------------------------
// Small binary readers/writers (LE)
// ---------------------------------------------------------------------------
pub struct W {
    pub b: Vec<u8>,
}
impl W {
    pub fn new() -> Self {
        W { b: Vec::with_capacity(256) }
    }
    pub fn u8(&mut self, v: u8) { self.b.push(v); }
    pub fn u16(&mut self, v: u16) { self.b.extend_from_slice(&v.to_le_bytes()); }
    pub fn u32(&mut self, v: u32) { self.b.extend_from_slice(&v.to_le_bytes()); }
    pub fn i8(&mut self, v: i8) { self.b.push(v as u8); }
    pub fn i32(&mut self, v: i32) { self.b.extend_from_slice(&v.to_le_bytes()); }
    pub fn f32(&mut self, v: f32) { self.b.extend_from_slice(&v.to_le_bytes()); }
    pub fn bytes(&mut self, v: &[u8]) { self.b.extend_from_slice(v); }
    /// fixed-length byte field (padded with zeros)
    pub fn strf(&mut self, s: &str, n: usize) {
        let b = s.as_bytes();
        let take = b.len().min(n).min(64);
        self.b.extend_from_slice(&b[..take]);
        for _ in take..n.min(64) {
            self.b.push(0);
        }
    }
    pub fn into_vec(self) -> Vec<u8> { self.b }
}

pub struct R<'a> {
    pub b: &'a [u8],
    pub p: usize,
}
impl<'a> R<'a> {
    pub fn new(b: &'a [u8]) -> Self { R { b, p: 0 } }
    pub fn u8(&mut self) -> u8 {
        let v = *self.b.get(self.p).unwrap_or(&0);
        self.p += 1;
        v
    }
    pub fn u16(&mut self) -> u16 {
        let mut v = [0u8; 2];
        v.copy_from_slice(&self.b.get(self.p..self.p + 2).unwrap_or(&[0, 0]));
        self.p += 2;
        u16::from_le_bytes(v)
    }
    pub fn u32(&mut self) -> u32 {
        let mut v = [0u8; 4];
        v.copy_from_slice(&self.b.get(self.p..self.p + 4).unwrap_or(&[0, 0, 0, 0]));
        self.p += 4;
        u32::from_le_bytes(v)
    }
    pub fn i8(&mut self) -> i8 { self.u8() as i8 }
    pub fn i16(&mut self) -> i16 { self.u16() as i16 }
    pub fn i32(&mut self) -> i32 { self.u32() as i32 }
    pub fn f32(&mut self) -> f32 {
        let mut v = [0u8; 4];
        v.copy_from_slice(&self.b.get(self.p..self.p + 4).unwrap_or(&[0, 0, 0, 0]));
        self.p += 4;
        f32::from_le_bytes(v)
    }
    pub fn bytes(&mut self, n: usize) -> &'a [u8] {
        let e = (self.p + n).min(self.b.len());
        let s = &self.b[self.p..e];
        self.p = e;
        s
    }
    pub fn strf(&mut self, n: usize) -> String {
        let s = self.bytes(n);
        let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        String::from_utf8_lossy(&s[..end]).into_owned()
    }
    pub fn eof(&self) -> bool { self.p >= self.b.len() }
    /// everything not consumed yet (the payload tail)
    pub fn rest(&self) -> &'a [u8] {
        &self.b[self.p.min(self.b.len())..]
    }
}

// ---------------------------------------------------------------------------
// Frame encode/decode
// ---------------------------------------------------------------------------
/// encode a full frame into `out` (cleared)
pub fn encode_frame(id: u16, payload: &[u8], out: &mut Vec<u8>) {
    out.clear();
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
}

/// try decode one frame from a receive buffer; returns (id, payload_len) or None
pub fn peek_frame(buf: &[u8]) -> Option<(u16, usize)> {
    if buf.len() < 4 {
        return None;
    }
    let id = u16::from_le_bytes([buf[0], buf[1]]);
    let len = u16::from_le_bytes([buf[2], buf[3]]) as usize;
    if buf.len() < 4 + len {
        return None;
    }
    Some((id, len))
}

/// encode item for the wire (compact)
pub fn encode_item(it: &lf_rpg::Item, w: &mut W) {
    w.strf(&it.key, 20);
    w.u8(it.kind as u8);
    w.u8(it.slot.map(|s| s as u8).unwrap_or(255));
    w.u8(it.rarity as u8);
    w.u8(it.count as u8);
    w.f32(it.atk);
    w.f32(it.def);
    w.f32(it.hp);
    w.f32(it.mp);
    w.f32(it.crit);
    w.f32(it.dodge);
    w.f32(it.heal);
    w.f32(it.mana);
    w.u8(it.enchant as u8);
    w.u16(it.val as u16);
    w.strf(&it.name, 40);
}
pub fn decode_item(r: &mut R) -> lf_rpg::Item {
    use lf_rpg::{Item, ItemKind, Slot};
    let key = r.strf(20);
    let kind = match r.u8() { 0 => ItemKind::Weapon, 1 => ItemKind::Armor, 2 => ItemKind::Trinket, 3 => ItemKind::Potion, _ => ItemKind::Material };
    let slot = match r.u8() { 0 => Some(Slot::Weapon), 1 => Some(Slot::Armor), 2 => Some(Slot::Trinket), _ => None };
    let rarity = r.u8();
    let count = r.u8() as u32;
    let atk = r.f32();
    let def = r.f32();
    let hp = r.f32();
    let mp = r.f32();
    let crit = r.f32();
    let dodge = r.f32();
    let heal = r.f32();
    let mana = r.f32();
    let enchant = r.u8();
    let val = r.u16() as u32;
    let name = r.strf(40);
    Item { key, name, kind, slot, rarity: rarity as u32, count, atk, def, hp, mp, spd: 0.0, crit, dodge, heal, mana, enchant: enchant as u32, val }
}
