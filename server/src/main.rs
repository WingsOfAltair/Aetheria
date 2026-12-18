//! ============================================================================
//! AETHERIA ONLINE SERVER — Lumenforge engine
//! std-only: TCP listener + hand-rolled WebSocket (RFC 6455) on :1337
//! Authoritative world: WorldSim @ 20 Hz, anti-cheat + saves in SQLite,
//! also serves the web client (web/dist) over plain HTTP on the same port.
//! ============================================================================

mod ws;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lf_net::{
    encode_frame, encode_item, peek_frame,
    R, W,
    M_ABILITY, M_AH_BID, M_AH_BUY, M_AH_CANCEL, M_AH_LIST, M_ATTACK, M_BUILD, M_CHAT, M_CRAFT,
    M_CREA_DEL, M_CREA_DONE, M_CREA_ERR, M_CREA_LIST, M_CREA_REQ, M_CREA_SEL,
    M_ENT_UPD, M_EVT, M_FULL, M_GM_KICK_BOT, M_GM_SPAWN_BOT, M_GM_TELEPORT, M_HELLO, M_INTERACT,
    M_ITEM_USE, M_KICK, M_MERCHANT_DELIST, M_MERCHANT_LIST, M_MOVE, M_MOVE_ITEM, M_MOUNT,
    M_PARTY_INVITE, M_PARTY_INV_RES, M_PARTY_KICK, M_PARTY_LEAVE, M_PARTY_REQ, M_PARTY_RES, M_PARTY_STATE, M_PING, M_RUN, M_LOOT,
    M_LOOT_BAG, M_LOOT_ROLL, M_QUEST_ABANDON, M_QUEST_ACCEPT, M_SAVE_REQ,
    M_SHOP_BUY, M_SHOP_SELL,
    M_ENCHANT, M_EQUIP, M_TRADE_CANCEL, M_TRADE_CONFIRM, M_TRADE_OFFER, M_TRADE_REQ,
    M_EDIT_CAMP, M_EDIT_NODE, M_EDIT_PORTAL, M_EDIT_TILE, M_RESET_LEVEL, M_SAVE_LEVEL,
    M_LOGIN, M_REGISTER, M_AUTH_RESULT, M_LOGOUT,
    M_FRIEND_ADD, M_FRIEND_ADD_NAME, M_FRIEND_DEL, M_BLOCK_ADD, M_BLOCK_DEL, M_SOCIAL_REQ, M_SOCIAL_STATE,
    CHAT_GENERAL, CHAT_PARTY, CHAT_GLOBAL, CHAT_FRIENDS, CHAT_PRIVATE,
    AUTH_OK, AUTH_TAKEN, AUTH_NO_ACCOUNT, AUTH_BAD_PASSWORD, AUTH_PASSWORD_SHORT,
    AUTH_CONFIRM_MISMATCH, AUTH_BAD_NAME, AUTH_NO_DB,
};
use lf_game::{Action, SaveSystem, SimEvent, WorldSim};
use lf_game::save::hash_password;

const PORT: u16 = 1337;
const TICK_MS: u64 = 50; // 20 Hz
const M_DISCONNECT: u16 = 64; // internal: client thread gone

type Inbound = (u32, u16, Vec<u8>); // slot, msg_id, payload

/// Messages for a client's writer thread: a payload frame, or a directive
/// to close the TCP connection (used by kicks so the client gets a clean
/// close and reconnects to a fresh slot instead of a half-dead one).
enum WMsg {
    Frame(Vec<u8>),
    Close,
    /// Idle keepalive ping (opcode 0x9): sent when a client's read times out so
    /// a quiet connection (title/selection screens send nothing) isn't torn
    /// down by the 15 s read timeout. Browsers auto-pong; a dead client
    /// eventually fails the ping write.
    Ping,
}

// ---------------------------------------------------------------------------
// Shared world
// ---------------------------------------------------------------------------
struct World {
    sim: WorldSim,
    saves: Option<SaveSystem>,
    world_version: u32,
    clients: HashMap<u32, Sender<WMsg>>,
    slot_zone: HashMap<u32, u32>,
    /// account bound to each socket (set on M_LOGIN/M_REGISTER, cleared on
    /// M_LOGOUT / disconnect) — drives the per-account character list.
    slot_account: HashMap<u32, String>,
    /// last-encoded loot-bag fingerprint (id, item count) per bag — the ENT_UPD
    /// bag section rides a dirty flag so an unchanged bag set costs one byte
    bag_fp: Vec<(u32, u16)>,
    /// last-broadcast party snapshot generation — M_PARTY_STATE only rides the
    /// wire when the party/invite/request set actually changed
    last_party_ver: u32,
    tick_n: u64,
}

impl World {
    fn client_pid(&self, slot: u32) -> u32 {
        if let Some(p) = self.sim.players.iter().find(|p| p.net_slot == slot) {
            return p.id;
        }
        0
    }

    fn send(&self, slot: u32, frame: &[u8]) {
        if let Some(tx) = self.clients.get(&slot) {
            let _ = tx.send(WMsg::Frame(frame.to_vec()));
        }
    }

    fn broadcast(&self, frame: &[u8]) {
        for tx in self.clients.values() {
            let _ = tx.send(WMsg::Frame(frame.to_vec()));
        }
    }

    // ----- join / leave -----------------------------------------------------
    fn hello(&mut self, slot: u32, p: &[u8]) {
        let mut r = R::new(p);
        let name = r.strf(32).trim().to_string();
        let cls = r.u8() as u32;
        let lvl = r.u16() as u32;
        let want_gm = r.u8() != 0;
        self.join_char(slot, &name, cls, lvl, want_gm);
    }

    /// M_CREA_REQ — the title/creation screen's join request: the same
    /// identity fields as M_HELLO plus race and nine stat slots. Stats are
    /// derived server-side from class/level (like a plain join), so only the
    /// name, class, level and GM flag matter here. Replies M_CREA_DONE after
    /// the full state so the client flips out of the title screen.
    fn crea_req(&mut self, slot: u32, p: &[u8]) {
        let mut r = R::new(p);
        let _sub = r.u8();
        let name = r.strf(32).trim().to_string();
        let cls = r.u8() as u32;
        let _race = r.u8();
        let lvl = r.u16() as u32;
        let want_gm = r.u8() != 0;
        for _ in 0..9 {
            let _ = r.u16(); // creation stats — derived server-side
        }
        if name.is_empty() || name.len() > 25 {
            self.kick(slot, "bad name");
            return;
        }
        // A name ANOTHER account already owns is a taken name: answer inline
        // with M_CREA_ERR so the creation screen can show the reason next to
        // the name input — the shared join core below would kick the socket
        // ("belongs to another account"), which reads as a fatal disconnect
        // for what is a form error. Your own existing name still rejoins (the
        // quick-join path rides this request).
        if let Some(s) = &self.saves {
            if let Some(owner) = s.owner_of(&name) {
                if !owner.is_empty()
                    && self.slot_account.get(&slot).map(|u| u != &owner).unwrap_or(false)
                {
                    println!("[auth] {name}: creation refused — belongs to {owner}");
                    let mut w = W::new();
                    w.strf(&format!("{name} belongs to another account"), 64);
                    let mut f = Vec::new();
                    encode_frame(M_CREA_ERR, &w.into_vec(), &mut f);
                    self.send(slot, &f);
                    return;
                }
            }
        }
        println!("[crea] {name}: join request (class {cls} level {lvl})");
        self.join_char(slot, &name, cls, lvl, want_gm);
        let mut f = Vec::new();
        encode_frame(M_CREA_DONE, &[], &mut f);
        self.send(slot, &f);
    }

    // ----- accounts -------------------------------------------------------

    /// M_LOGIN / M_REGISTER — the account gate. Validate the username, check
    /// (or create) the account, and reply M_AUTH_RESULT. On success the slot
    /// is bound to the account: every later M_CREA_SEL lists only that
    /// account's characters and every join claims unowned characters for it.
    /// The binding stores the account's OWN spelling of the username (the
    /// stored row's name), never whatever casing the client typed: a NOCASE
    /// lookup resolves "ALICE" to the row "alice", and the owner column
    /// stores that same spelling, so list_for_owner matches no matter how
    /// the username was typed at sign-in.
    fn auth(&mut self, slot: u32, register: bool, p: &[u8]) {
        let mut r = R::new(p);
        let _sub = r.u8();
        let user = r.strf(24).trim().to_string();
        let pass = r.strf(32);
        let confirm = if register { r.strf(32) } else { String::new() };

        let name_ok = user.len() >= 3
            && user.len() <= 20
            && user.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !name_ok {
            self.auth_reply(slot, register, false, AUTH_BAD_NAME, &user, "username: 3-20 chars [A-Z0-9-_]");
            return;
        }
        // decide under the self.saves borrow, reply after it ends
        let mut ok = false;
        let mut code = AUTH_NO_DB;
        let mut msg = "";
        let mut sign_in: Option<String> = None;
        if let Some(s) = &self.saves {
            if register {
                if pass.len() < 4 {
                    code = AUTH_PASSWORD_SHORT;
                    msg = "password: 4+ chars";
                } else if confirm != pass {
                    code = AUTH_CONFIRM_MISMATCH;
                    msg = "passwords do not match";
                } else if s.find_account(&user).is_some() {
                    code = AUTH_TAKEN;
                    msg = "that username is taken";
                } else if let Some(acc) = s.create_account(&user, pass.as_bytes()) {
                    ok = true;
                    code = AUTH_OK;
                    msg = "account created";
                    sign_in = Some(acc.name);
                } else {
                    code = AUTH_NO_DB;
                    msg = "could not create the account";
                }
            } else {
                match s.find_account(&user) {
                    None => {
                        code = AUTH_NO_ACCOUNT;
                        msg = "no such account";
                    }
                    Some(acc) => {
                        if hash_password(&acc.salt, pass.as_bytes()) == acc.hash {
                            ok = true;
                            code = AUTH_OK;
                            msg = "signed in";
                            sign_in = Some(acc.name);
                        } else {
                            code = AUTH_BAD_PASSWORD;
                            msg = "wrong password";
                        }
                    }
                }
            }
        } else {
            code = AUTH_NO_DB;
            msg = "server has no database";
        }
        if let Some(u) = sign_in {
            // Single session per account: newest sign-in wins. An older slot
            // still bound to the account is kicked (char saved, socket closed)
            // so the new client takes the account over.
            let prev: Vec<u32> = self
                .slot_account
                .iter()
                .filter(|(s, acc)| **s != slot && **acc == u)
                .map(|(s, _)| *s)
                .collect();
            for old in prev {
                self.kick(old, "account signed in from another session");
            }
            self.slot_account.insert(slot, u);
            println!("[auth] slot {slot}: {user} {}", if register { "registered" } else { "signed in" });
        } else {
            println!("[auth] slot {slot}: {user} rejected ({msg})");
        }
        self.auth_reply(slot, register, ok, code, &user, msg);
    }

    /// M_AUTH_RESULT — sub, ok, code, user strf(24), msg strf(48).
    fn auth_reply(&mut self, slot: u32, register: bool, ok: bool, code: u8, user: &str, msg: &str) {
        let mut w = W::new();
        w.u8(if register { 1 } else { 0 });
        w.u8(if ok { 1 } else { 0 });
        w.u8(code);
        w.strf(user, 24);
        w.strf(msg, 48);
        let mut f = Vec::new();
        encode_frame(M_AUTH_RESULT, &w.b, &mut f);
        self.send(slot, &f);
    }

    /// M_CREA_SEL — the selection screen's saved-character list request.
    /// Signed-in slots get only their own characters; an account-less socket
    /// gets an empty list — the old every-character reply leaked every
    /// account's characters onto the selection screen (the reconnect-after-
    /// kick dump); the client's session resume re-binds the account.
    fn crea_sel(&mut self, slot: u32, p: &[u8]) {
        let mut r = R::new(p);
        let _sub = r.u8();
        let offset = r.u32();
        let _limit = r.u32(); // client paginates locally; send everything
        let owner = self.slot_account.get(&slot).cloned();
        self.crea_list_reply(slot, offset, owner.as_deref());
    }

    /// M_CREA_DEL — the selection screen's Delete button: drop a saved
    /// character (all five tables), then reply with the refreshed list so the
    /// deleted card disappears client-side without a second request. Only the
    /// owning account (or an unowned legacy character) may delete.
    fn crea_del(&mut self, slot: u32, p: &[u8]) {
        let mut r = R::new(p);
        let _sub = r.u8();
        let name = r.strf(32).trim().to_string();
        let mut owned = true;
        if let Some(s) = &self.saves {
            if let Some(owner) = s.owner_of(&name) {
                if !owner.is_empty() {
                    owned = self.slot_account.get(&slot).map(|u| u == &owner).unwrap_or(false);
                }
            }
        }
        if owned {
            if let Some(s) = &self.saves {
                if let Err(e) = s.delete(&name) {
                    eprintln!("[crea] delete {}: {}", name, e);
                }
            }
            println!("[crea] {}: deleted", name);
        } else {
            println!("[crea] {}: delete refused (owned by another account)", name);
        }
        let owner = self.slot_account.get(&slot).cloned();
        self.crea_list_reply(slot, 0, owner.as_deref());
    }

    /// Encode the saved-character list reply (M_CREA_LIST, sub_id = 1).
    /// `owner`: the signed-in account's characters; None = an account-less
    /// socket — an empty list (the old every-character reply leaked every
    /// account's characters).
    fn crea_list_reply(&mut self, slot: u32, offset: u32, owner: Option<&str>) {
        let mut w = W::new();
        w.u8(1); // sub_id = 1 (selection list)
        let chars: Vec<(String, u32, u32)> = match (&self.saves, owner) {
            (Some(s), Some(user)) => s
                .list_for_owner(user)
                .unwrap_or_default()
                .into_iter()
                .skip(offset as usize)
                .map(|(n, c, l, _seen)| (n, c, l))
                .collect(),
            _ => Vec::new(),
        };
        w.u32(chars.len() as u32);
        for (name, cls, level) in chars {
            w.u32(0); // pid — the selection list carries no entity id
            w.strf(&name, 32);
            w.u8(cls.min(255) as u8);
            w.u8(0); // race — derived server-side
            w.u8(level.min(255) as u8);
            w.u8(0); // gm
            w.u32(0); // xp
            w.u32(0); // gold
        }
        let mut f = Vec::new();
        encode_frame(M_CREA_LIST, &w.b, &mut f);
        self.send(slot, &f);
    }

    /// Shared join core for M_HELLO and M_CREA_REQ: name validation,
    /// same-socket re-join, cross-socket takeover, saved-character lookup,
    /// spawn and full-state send.
    fn join_char(&mut self, slot: u32, name: &str, cls: u32, lvl: u32, want_gm: bool) {
        // Name limit: the server's 25-char cap (the wire field carries 32).
        // The client validates the name inline on the creation screen
        // (confirm_creation) — a typed over-length name shows "pick a shorter
        // name" instead of landing here — so this kick only catches malformed
        // or malicious clients.
        if name.is_empty() || name.len() > 25 {
            self.kick(slot, "bad name");
            return;
        }
        // Re-HELLO on a socket that already has an entity in the world
        // (key-repeat HELLO spam, or re-joining on the same socket).
        let old = self.client_pid(slot);
        if old != 0 {
            let (oname, obot) = self
                .sim
                .player(old)
                .map(|pl| (pl.name.clone(), pl.bot.is_none()))
                .unwrap_or_default();
            if oname == name {
                // identical re-join: just re-send the full state
                for f in self.encode_full_for(slot, old) {
                    self.send(slot, &f);
                }
                let ps = self.encode_party_state();
                self.send(slot, &ps);
                return;
            }
            // switching characters on a live socket: save + drop the old
            // entity first so two players never share one net_slot
            if !obot {
                if let (Some(saves), Some(cs)) = (&self.saves, self.sim.char_snapshot(old)) {
                    if let Err(e) = saves.save(&cs) {
                        eprintln!("[db] save {name}: {e}", name = oname);
                    }
                }
                println!("[world] {oname} left the world (switch)");
            }
            self.sim.remove_player(old);
        }
        // Same name on another live socket = the same character re-joining
        // from a second session (web tab + desktop client, two browsers…).
        // Hand the entity over to this socket and close the old one
        // (standard re-login) instead of rejecting the new client.
        if let Some(ex) = self
            .sim
            .players
            .iter()
            .find(|pl| pl.name == name && pl.bot.is_none())
        {
            let (pid, old_slot) = (ex.id, ex.net_slot);
            if let Some(pl) = self.sim.player_mut(pid) {
                pl.net_slot = slot;
            }
            for f in self.encode_full_for(slot, pid) {
                self.send(slot, &f);
            }
            let ps = self.encode_party_state();
            self.send(slot, &ps);
            println!("[world] {name} re-joined: slot {slot} takes over slot {old_slot}");
            self.kick(old_slot, "rejoined from another session");
            return;
        }
        // ---- account ownership (before the saved lookup + spawn) ----
        // Someone else's character on an account slot = refused join.
        let reject = {
            let mut rej: Option<String> = None;
            if let Some(s) = &self.saves {
                let owner = s.owner_of(&name).unwrap_or_default();
                if !owner.is_empty()
                    && self.slot_account.get(&slot).map(|u| u != &owner).unwrap_or(false)
                {
                    rej = Some(owner);
                }
            }
            rej
        };
        if let Some(owner) = reject {
            println!("[auth] {name}: join refused — belongs to {owner}");
            self.kick(slot, &format!("{name} belongs to another account"));
            return;
        }
        let saved = self.saves.as_ref().and_then(|s| s.load(&name).ok().flatten());
        let (cls, level, tier, gm) = match &saved {
            Some(cs) => (cs.cls, cs.level.max(1), cs.tier, cs.gm || want_gm),
            None => (cls.min(2), lvl.clamp(1, 99), 0, want_gm),
        };
        let pid = self.sim.spawn_player(name.to_string(), cls, level, tier, saved.as_ref());
        if let Some(pl) = self.sim.player_mut(pid) {
            pl.net_slot = slot;
            pl.gm = pl.gm || gm;
        }
        println!("[world] {name} joined (class {cls} level {level}{gm})");
        // Claim unowned characters for the signed-in account. New characters
        // (no saved row yet) get their row written now so the claim sticks
        // through later saves (save() keeps an existing row's owner).
        if let Some(s) = &self.saves {
            if s.owner_of(&name).unwrap_or_default().is_empty() {
                if let Some(user) = self.slot_account.get(&slot).cloned() {
                    s.set_owner(&name, &user);
                    if saved.is_none() {
                        if let Some(cs) = self.sim.char_snapshot(pid) {
                            let mut cs = cs;
                            cs.owner = user;
                            if let Err(e) = s.save(&cs) {
                                eprintln!("[db] save {name}: {e}");
                            }
                        }
                    }
                }
            }
        }
        for f in self.encode_full_for(slot, pid) {
            self.send(slot, &f);
        }
        let ps = self.encode_party_state();
        self.send(slot, &ps);
        // friends/blocks snapshot + stored private messages (PMs sent while
        // this character was offline)
        self.social_state(slot);
        self.deliver_pms(slot);
    }

    fn kick(&mut self, slot: u32, reason: &str) {
        // Free the slot's entity (if any) so its name is released and no
        // half-dead socket keeps a player in the world; save first.
        let pid = self.client_pid(slot);
        if pid != 0 {
            if let Some(pl) = self.sim.player(pid) {
                if pl.bot.is_none() {
                    if let (Some(saves), Some(cs)) = (&self.saves, self.sim.char_snapshot(pid)) {
                        if let Err(e) = saves.save(&cs) {
                            eprintln!("[db] save {name}: {e}", name = pl.name);
                        }
                    }
                }
                println!("[world] {name} kicked: {reason}", name = pl.name);
            }
            self.sim.remove_player(pid);
        } else {
            println!("[world] slot {slot} closed: {reason}");
        }
        let mut w = W::new();
        w.strf(reason, 64);
        let mut f = Vec::new();
        encode_frame(M_KICK, &w.into_vec(), &mut f);
        if let Some(tx) = self.clients.get(&slot) {
            let _ = tx.send(WMsg::Frame(f));
            let _ = tx.send(WMsg::Close); // flush KICK, then close the socket
        }
        let _ = self.clients.remove(&slot);
        let _ = self.slot_zone.remove(&slot);
        self.slot_account.remove(&slot);
    }

    fn leave(&mut self, slot: u32) {
        let pid = self.client_pid(slot);
        if pid != 0 {
            if let Some(pl) = self.sim.player(pid) {
                if pl.bot.is_none() {
                    if let (Some(saves), Some(cs)) = (&self.saves, self.sim.char_snapshot(pid)) {
                        if let Err(e) = saves.save(&cs) {
                            eprintln!("[db] save {name}: {e}", name = pl.name);
                        }
                    }
                }
                println!("[world] {} left (level {})", pl.name, pl.level);
            }
            self.sim.remove_player(pid);
        }
        let _ = self.clients.remove(&slot);
        let _ = self.slot_zone.remove(&slot);
        self.slot_account.remove(&slot);
    }

    /// In-world LOG OUT (options menu): the character leaves the world —
    /// saved + dropped from the sim — while the socket KEEPS its account
    /// binding, so the selection screen lists this account's characters
    /// again. Replies M_CREA_LIST (the client flips to Selection).
    fn world_logout(&mut self, slot: u32) {
        let pid = self.client_pid(slot);
        if pid != 0 {
            if let Some(pl) = self.sim.player(pid) {
                if pl.bot.is_none() {
                    if let (Some(saves), Some(cs)) = (&self.saves, self.sim.char_snapshot(pid)) {
                        if let Err(e) = saves.save(&cs) {
                            eprintln!("[db] save {name}: {e}", name = pl.name);
                        }
                    }
                }
                println!("[world] {} logged out to selection (level {})", pl.name, pl.level);
            }
            self.sim.remove_player(pid);
        }
        let owner = self.slot_account.get(&slot).cloned();
        self.crea_list_reply(slot, 0, owner.as_deref());
    }

    // ----- friends / blocks / chat ------------------------------------------

    /// The account behind a player's character ("" = bot, unowned or unknown).
    fn account_of(&self, pid: u32) -> String {
        let name = self.sim.player(pid).map(|p| p.name.clone());
        match (name, &self.saves) {
            (Some(n), Some(s)) => s.owner_of(&n).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// Does `owner`'s block list contain `name` (NOCASE compare)?
    fn blocks(&self, owner: &str, name: &str) -> bool {
        !owner.is_empty()
            && !name.is_empty()
            && self
                .saves
                .as_ref()
                .map(|s| s.list_blocks(owner).iter().any(|b| b.eq_ignore_ascii_case(name)))
                .unwrap_or(false)
    }

    /// The target has the sender blocked? (party invites + join requests —
    /// the blocked party is always the sender of the message/invite)
    fn invite_blocked(&self, sender: u32, target: u32) -> bool {
        let tacc = self.account_of(target);
        let sacc = self.account_of(sender);
        self.blocks(&tacc, &sacc)
    }

    /// A one-slot system notice: a SimEvent::System as an M_EVT frame aimed at
    /// one slot (block refusals, social feedback) — no broadcast leak.
    fn system_to(&self, slot: u32, text: &str) {
        let mut p = Vec::new();
        SimEvent::System { text: text.to_string() }.encode(&mut p);
        let mut f = Vec::new();
        encode_frame(M_EVT, &p, &mut f);
        self.send(slot, &f);
    }

    /// M_SOCIAL_STATE — the friends/blocks snapshot for a slot's account:
    /// friends with their online flag + online character name, and the block
    /// list with online character names.
    fn social_state(&self, slot: u32) {
        let mut w = W::new();
        let user = self.slot_account.get(&slot).cloned().unwrap_or_default();
        // account -> online character name (first character found)
        let mut online: HashMap<String, String> = HashMap::new();
        if let Some(s) = &self.saves {
            for p in &self.sim.players {
                if p.bot.is_some() {
                    continue;
                }
                if let Some(owner) = s.owner_of(&p.name) {
                    if !owner.is_empty() {
                        online.entry(owner).or_insert(p.name.clone());
                    }
                }
            }
        }
        let friends: Vec<String> = if user.is_empty() {
            Vec::new()
        } else {
            self.saves.as_ref().map(|s| s.list_friends(&user)).unwrap_or_default()
        };
        let blocks: Vec<String> = if user.is_empty() {
            Vec::new()
        } else {
            self.saves.as_ref().map(|s| s.list_blocks(&user)).unwrap_or_default()
        };
        w.u16(friends.len() as u16);
        for f in &friends {
            w.strf(f, 24);
            w.u8(online.contains_key(f) as u8);
            w.strf(online.get(f).map(|s| s.as_str()).unwrap_or(""), 32);
        }
        w.u16(blocks.len() as u16);
        for b in &blocks {
            w.strf(b, 24);
            w.strf(online.get(b).map(|s| s.as_str()).unwrap_or(""), 32);
        }
        let mut f = Vec::new();
        encode_frame(M_SOCIAL_STATE, &w.b, &mut f);
        self.send(slot, &f);
    }

    /// M_FRIEND_ADD — add the target player's account to the sender's friend
    /// list (u32 target pid). Bots and unowned characters have no account:
    /// refused; a self-add is refused too.
    fn friend_add(&self, slot: u32, p: &[u8]) {
        let mut r = R::new(p);
        let target = r.u32();
        let tacc = self.account_of(target);
        let user = self.slot_account.get(&slot).cloned().unwrap_or_default();
        if tacc.is_empty() {
            self.system_to(slot, "that player has no account");
            return;
        }
        if tacc.eq_ignore_ascii_case(&user) {
            self.system_to(slot, "you can't add yourself");
            return;
        }
        if let Some(s) = &self.saves {
            s.add_friend(&user, &tacc);
        }
        self.social_state(slot);
    }

    /// M_FRIEND_ADD_NAME — add a friend by typing the character's name
    /// (strf(32)): the character's owning account joins the sender's friend
    /// list. Distance and online state don't matter — the account resolves
    /// from the save database, so an offline character works too. A name
    /// nobody saved, an unowned legacy character, or your own character are
    /// each refused with a system notice.
    fn friend_add_name(&self, slot: u32, p: &[u8]) {
        let mut r = R::new(p);
        let name = r.strf(32).trim().to_string();
        let user = self.slot_account.get(&slot).cloned().unwrap_or_default();
        if name.is_empty() {
            self.system_to(slot, "type a character name");
            return;
        }
        match &self.saves {
            None => self.system_to(slot, "no such character"),
            Some(s) => match s.owner_of(&name) {
                // no saved character by that name at all
                None => self.system_to(slot, "no such character"),
                // a saved character nobody owns (legacy row): no account to add
                Some(tacc) if tacc.is_empty() => self.system_to(slot, "that character has no account"),
                Some(tacc) => {
                    if tacc.eq_ignore_ascii_case(&user) {
                        self.system_to(slot, "you can't add yourself");
                        return;
                    }
                    s.add_friend(&user, &tacc);
                    self.social_state(slot);
                }
            },
        }
    }

    /// M_BLOCK_ADD — block the target player's account: their chat, private
    /// messages and party invites stop reaching you (and yours stop reaching
    /// them). Bots and unowned characters: refused.
    fn block_add(&self, slot: u32, p: &[u8]) {
        let mut r = R::new(p);
        let target = r.u32();
        let tacc = self.account_of(target);
        let user = self.slot_account.get(&slot).cloned().unwrap_or_default();
        if tacc.is_empty() {
            self.system_to(slot, "that player has no account");
            return;
        }
        if tacc.eq_ignore_ascii_case(&user) {
            self.system_to(slot, "you can't block yourself");
            return;
        }
        if let Some(s) = &self.saves {
            s.add_block(&user, &tacc);
        }
        self.social_state(slot);
    }

    /// Deliver the account's stored private messages: each becomes a direct
    /// M_EVT Chat event (from = 0, the sender's name rides the target field)
    /// aimed at this slot — no routing needed, they were written while the
    /// receiver was offline.
    fn deliver_pms(&self, slot: u32) {
        let Some(user) = self.slot_account.get(&slot).cloned() else { return };
        let pms = match &self.saves {
            Some(s) => s.unread_pms(&user),
            None => Vec::new(),
        };
        if pms.is_empty() {
            return;
        }
        for (_from_acc, from_name, body) in pms {
            let ev = SimEvent::Chat { from: 0, text: body, chan: CHAT_PRIVATE, target: from_name };
            let mut p = Vec::new();
            ev.encode(&mut p);
            let mut f = Vec::new();
            encode_frame(M_EVT, &p, &mut f);
            self.send(slot, &f);
        }
        if let Some(s) = &self.saves {
            s.mark_pms_read(&user);
        }
    }

    /// Route one Chat event to its channel's audience:
    /// - GENERAL: everyone in the sender's zone
    /// - PARTY:   the sender's party members
    /// - GLOBAL:  everyone online
    /// - FRIENDS: online friends of the sender's account
    /// - PRIVATE: the target's character (live) — or a stored PM when they're
    ///   offline (the sender still sees their own line)
    /// Every channel also checks the receiver side: a receiver who has the
    /// sender's account blocked does not get the line.
    fn route_chat(
        &self,
        clients: &HashMap<u32, Sender<WMsg>>,
        from: u32,
        text: &str,
        chan: u8,
        target: &str,
        f: &[u8],
    ) {
        let from_slot = self.sim.player(from).map(|p| p.net_slot).unwrap_or(0);
        let from_zone = self.sim.player(from).map(|p| p.zone);
        let from_party = self.sim.player(from).map(|p| p.party).unwrap_or(0);
        let from_name = self.sim.player(from).map(|p| p.name.clone()).unwrap_or_default();
        let from_acc = self.account_of(from);
        let friends: Vec<String> = if chan == CHAT_FRIENDS && !from_acc.is_empty() {
            self.saves.as_ref().map(|s| s.list_friends(&from_acc)).unwrap_or_default()
        } else {
            Vec::new()
        };
        // private target: their character when they're on right now
        let online_target = if chan == CHAT_PRIVATE {
            self.sim.players.iter().find(|p| p.bot.is_none() && p.name == target)
        } else {
            None
        };
        let pm_slot = online_target.map(|p| p.net_slot);
        // the target's account (block checks + PM storage)
        let pm_acc = if chan == CHAT_PRIVATE {
            match online_target {
                Some(tp) => self.account_of(tp.id),
                None => match &self.saves {
                    // an offline target is a character name (owner) or an account
                    Some(s) => s.owner_of(target).unwrap_or_else(|| target.to_string()),
                    None => target.to_string(),
                },
            }
        } else {
            String::new()
        };
        // PM block checks: either side blocked the other -> refused
        if chan == CHAT_PRIVATE && (self.blocks(&pm_acc, &from_acc) || self.blocks(&from_acc, &pm_acc)) {
            self.system_to(from_slot, "that player is blocked");
            return;
        }
        for (slot, tx) in clients {
            let pid = self.client_pid(*slot);
            if pid == 0 {
                continue;
            }
            let p = self.sim.player(pid).unwrap();
            let in_channel = match chan {
                CHAT_GENERAL => *slot == from_slot || from_zone == Some(p.zone),
                CHAT_PARTY => *slot == from_slot || (from_party != 0 && p.party == from_party),
                CHAT_GLOBAL => true,
                CHAT_FRIENDS => {
                    *slot == from_slot
                        || (!from_acc.is_empty()
                            && friends.iter().any(|f2| f2.eq_ignore_ascii_case(&self.account_of(pid))))
                }
                CHAT_PRIVATE => *slot == from_slot || *slot == pm_slot.unwrap_or(0),
                _ => true,
            };
            if !in_channel {
                continue;
            }
            // receiver-side block: the receiver has the sender blocked
            if !from_acc.is_empty() {
                let recv_acc = self.account_of(pid);
                if self.blocks(&recv_acc, &from_acc) {
                    continue;
                }
            }
            let _ = tx.send(WMsg::Frame(f.to_vec()));
        }
        // a private message to an offline target: store it as a PM (delivered
        // on their next join) — the sender already saw their own line above
        if chan == CHAT_PRIVATE && pm_slot.is_none() {
            if let Some(s) = &self.saves {
                s.add_pm(&pm_acc, &from_acc, &from_name, text);
            }
        }
    }

    // ----- inbound actions ---------------------------------------------------
    fn handle(&mut self, slot: u32, id: u16, p: &[u8]) {
        if id == M_DISCONNECT {
            self.leave(slot);
            return;
        }
        if id == M_HELLO {
            self.hello(slot, p);
            return;
        }
        if id == M_CREA_REQ {
            // Title/creation screen join request: the same join core as
            // M_HELLO plus an M_CREA_DONE ack so the client leaves the
            // title screen.
            self.crea_req(slot, p);
            return;
        }
        if id == M_CREA_SEL {
            // Selection screen saved-character list request.
            self.crea_sel(slot, p);
            return;
        }
        if id == M_CREA_DEL {
            // Selection screen Delete button: drop the saved character and
            // refresh the list in the same reply (no second request needed).
            self.crea_del(slot, p);
            return;
        }
        if id == M_LOGIN || id == M_REGISTER {
            // Account gate: sign in / register. The selection screen is only
            // reachable after M_AUTH_RESULT lands ok (client-side).
            self.auth(slot, id == M_REGISTER, p);
            return;
        }
        if id == M_LOGOUT {
            let mut r = R::new(p);
            let sub = r.u8();
            if sub == 1 {
                // In-world options-menu LOG OUT: leave the world back to the
                // character selection screen — save + drop the entity, keep
                // the account binding, reply the refreshed list so the screen
                // renders without a second request.
                self.world_logout(slot);
            } else {
                // Selection screen LOG OUT: drop this socket's account.
                self.slot_account.remove(&slot);
                println!("[auth] slot {slot}: logged out");
            }
            return;
        }
        if id == M_SOCIAL_REQ {
            // re-request the friends/blocks snapshot
            self.social_state(slot);
            return;
        }
        if id == M_FRIEND_ADD {
            self.friend_add(slot, p);
            return;
        }
        if id == M_FRIEND_ADD_NAME {
            self.friend_add_name(slot, p);
            return;
        }
        if id == M_FRIEND_DEL {
            let mut r = R::new(p);
            let account = r.strf(24);
            if let (Some(s), Some(user)) = (&self.saves, self.slot_account.get(&slot).cloned()) {
                s.remove_friend(&user, &account);
            }
            self.social_state(slot);
            return;
        }
        if id == M_BLOCK_ADD {
            self.block_add(slot, p);
            return;
        }
        if id == M_BLOCK_DEL {
            let mut r = R::new(p);
            let account = r.strf(24);
            if let (Some(s), Some(user)) = (&self.saves, self.slot_account.get(&slot).cloned()) {
                s.remove_block(&user, &account);
            }
            self.social_state(slot);
            return;
        }
        if id == M_PING {
            let mut f = Vec::new();
            encode_frame(107, p, &mut f);
            self.send(slot, &f);
            return;
        }
        let pid = self.client_pid(slot);
        if pid == 0 {
            return;
        }
        let mut r = R::new(p);
        let a = match id {
            M_MOVE => {
                let dx = r.i8();
                let dy = r.i8();
                if let Some(pl) = self.sim.player_mut(pid) {
                    pl.inp.dx = dx;
                    pl.inp.dy = dy;
                }
                return;
            }
            M_ATTACK => Action::Attack(r.u32()),
            M_ABILITY => Action::Ability(r.u8()),
            M_ITEM_USE => Action::ItemUse(r.u8()),
            M_INTERACT => Action::Interact(r.u32()),
            M_CRAFT => Action::Craft(r.u32()),
            M_BUILD => Action::Build(r.u8(), r.i32(), r.i32()),
            M_ENCHANT => Action::Enchant(r.u8()),
            M_SHOP_BUY => Action::ShopBuy(r.u32()),
            M_SHOP_SELL => Action::ShopSell(r.u8()),
            M_EQUIP => Action::Equip(r.u8()),
            M_MOVE_ITEM => Action::MoveItem(r.u8(), r.u8()),
            M_TRADE_REQ => Action::TradeReq(r.u32()),
            M_TRADE_OFFER => Action::TradeOffer(r.u8(), r.u32(), r.u32()),
            M_TRADE_CONFIRM => Action::TradeConfirm,
            M_TRADE_CANCEL => Action::TradeCancel,
            M_MERCHANT_LIST => Action::MerchantList(r.u8(), r.u32(), r.u32()),
            M_MERCHANT_DELIST => Action::MerchantDelist(r.u32()),
            M_AH_LIST => Action::AhList(r.u8(), r.u32(), r.u32()),
            M_AH_BID => Action::AhBid(r.u32(), r.u32()),
            M_AH_BUY => Action::AhBuy(r.u32(), r.u32()),
            M_AH_CANCEL => Action::AhCancel(r.u32()),
            M_QUEST_ACCEPT => Action::QuestAccept(r.strf(24)),
            M_QUEST_ABANDON => Action::QuestAbandon(r.strf(24)),
            M_PARTY_INVITE => {
                let target = r.u32();
                // the target has the sender blocked: the invite never lands
                if self.invite_blocked(pid, target) {
                    self.system_to(slot, "that player is blocked");
                    return;
                }
                Action::PartyInvite(target)
            }
            M_PARTY_LEAVE => Action::PartyLeave,
            M_PARTY_REQ => {
                let target = r.u32();
                // the anchor has the requester blocked: the request never lands
                if self.invite_blocked(pid, target) {
                    self.system_to(slot, "that player is blocked");
                    return;
                }
                Action::PartyReq(target)
            }
            M_PARTY_RES => {
                let who = r.u32();
                let ok = r.u8();
                Action::PartyRes(who, ok)
            }
            M_PARTY_INV_RES => {
                let inviter = r.u32();
                let ok = r.u8();
                Action::PartyInvRes(inviter, ok)
            }
            M_PARTY_KICK => Action::PartyKick(r.u32()),
            M_LOOT_ROLL => {
                let roll_id = r.u32();
                let rule = r.u8();
                Action::LootRoll(roll_id, rule)
            }
            M_CHAT => {
                // chan byte + (private: target strf(24)) + text
                let mut cr = R::new(p);
                let chan = cr.u8();
                let target = if chan == CHAT_PRIVATE { cr.strf(24) } else { String::new() };
                let text = String::from_utf8_lossy(cr.rest()).into_owned();
                Action::Chat(chan, target, text)
            }
            M_GM_SPAWN_BOT => Action::GmSpawn(r.u8(), r.strf(20), r.u8(), r.u8(), r.u16()),
            M_GM_KICK_BOT => Action::GmKick(r.u32()),
            M_GM_TELEPORT => Action::GmTeleport(r.i32(), r.i32()),
            M_SAVE_REQ => Action::SaveReq,
            M_EDIT_TILE => Action::EditTile(r.u32(), r.i32(), r.i32(), r.u8(), r.u8(), r.u8()),
            M_EDIT_NODE => Action::EditNode(r.u32(), r.i32(), r.i32(), r.u8()),
            M_EDIT_CAMP => Action::EditCamp(r.u32(), r.i32(), r.i32()),
            M_EDIT_PORTAL => Action::EditPortal(r.u32(), r.i32(), r.i32(), r.u32()),
            M_SAVE_LEVEL => Action::SaveLevel(r.u32()),
            M_RESET_LEVEL => Action::ResetLevel(r.u32()),
            M_MOUNT => Action::SetMount(r.u8()),
            M_RUN => Action::SetRun(r.u8()),
            M_LOOT => Action::Loot,
            M_LOOT_BAG => Action::LootBag(r.u32()),
            _ => return,
        };
        // level-editor actions mutate the map -> re-sync that zone to everyone
        let edit_zone = match &a {
            Action::EditTile(z, _, _, _, _, _)
            | Action::EditNode(z, _, _, _)
            | Action::EditCamp(z, _, _)
            | Action::EditPortal(z, _, _, _)
            | Action::SaveLevel(z)
            | Action::ResetLevel(z) => Some(*z),
            _ => None,
        };
        self.sim.add_action(pid, a);
        if let Some(z) = edit_zone {
            self.world_version += 1;
            println!("[world] map edited in zone {z} -> re-sync");
            for f in self.encode_zone_bundle(z) {
                self.broadcast(&f);
            }
        }
    }

    // ----- full state encoders ----------------------------------------------
    fn encode_zone_bundle(&self, zone: u32) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let Some(map) = self.sim.zones.get(zone as usize) else {
            return out;
        };
        // sub 0: header
        let mut w = W::new();
        w.u8(0);
        w.u32(zone);
        w.i32(map.w);
        w.i32(map.h);
        w.u16(32); // rows per chunk
        frame(&mut out, M_FULL, w);
        // sub 1: map chunks (32 rows each: biome, solid, deco per tile)
        let rows = 32u16;
        for r0 in (0..map.h as u16).step_by(rows as usize) {
            let mut w = W::new();
            w.u8(1);
            w.u32(zone);
            w.u16(r0);
            for ry in r0 as i32..((r0 as i32) + 32).min(map.h) {
                for rx in 0..map.w {
                    let i = (ry * map.w + rx) as usize;
                    w.u8(map.biome[i]);
                    w.u8(map.solid[i]);
                    w.u8(map.deco[i]);
                }
            }
            if w.b.len() > 65535 {
                eprintln!("[net] map chunk too large ({}), skipping", w.b.len());
                continue;
            }
            frame(&mut out, M_FULL, w);
        }
        // sub 2: zone statics (portals, nodes, npcs)
        let mut w = W::new();
        w.u8(2);
        w.u32(zone);
        let portals: Vec<_> = map.portals.iter().collect();
        w.u32(portals.len() as u32);
        for p in &portals {
            w.i32(p.x);
            w.i32(p.y);
            w.u32(p.target);
        }
        let nodes: Vec<_> = self.sim.nodes.iter().filter(|n| n.zone == zone).collect();
        w.u32(nodes.len() as u32);
        for n in &nodes {
            w.u32(n.id);
            w.i32(n.x);
            w.i32(n.y);
            w.u8(n.ty);
            w.u32(n.uses);
        }
        let npcs: Vec<_> = self.sim.npcs.iter().filter(|n| n.zone == zone).collect();
        w.u32(npcs.len() as u32);
        for n in &npcs {
            w.u32(n.id);
            w.strf(&n.name, 20);
            w.strf(&n.role, 24);
            w.f32(n.x);
            w.f32(n.y);
        }
        // loot bags — the zone bundle is the join/zone-change snapshot: a
        // client that joins or changes zone sees every chest / kill pile
        let bags: Vec<_> = self.sim.bags.iter().filter(|b| b.zone == zone).collect();
        w.u32(bags.len() as u32);
        for b in bags {
            w.u32(b.id);
            w.u32(b.zone);
            w.f32(b.x);
            w.f32(b.y);
            w.u8(b.kind);
            w.u16(b.items.len() as u16);
            for it in &b.items {
                encode_item(it, &mut w);
            }
        }
        frame(&mut out, M_FULL, w);
        out
    }

    fn encode_self(&self, pid: u32) -> Vec<u8> {
        let mut w = W::new();
        w.u8(3);
        w.u32(pid);
        if let Some(p) = self.sim.player(pid) {
            w.strf(&p.name, 32);
            w.u8(p.cls as u8);
            w.u32(p.level);
            w.u32(p.xp);
            w.u32(p.gold);
            w.u32(p.tier);
            w.f32(p.hp);
            w.f32(p.maxhp);
            w.f32(p.mp);
            w.f32(p.maxmp);
            w.u32(p.inv.len() as u32);
            for it in &p.inv {
                encode_item(it, &mut w);
            }
            w.u32(3); // eq slots
            for s in 0..3 {
                match &p.eq[s] {
                    Some(it) => {
                        w.u8(1);
                        encode_item(it, &mut w);
                    }
                    None => w.u8(0),
                }
            }
            w.u32(p.chest.len() as u32);
            for it in &p.chest {
                encode_item(it, &mut w);
            }
            let quests: Vec<_> = p.quests.iter().collect();
            w.u32(quests.len() as u32);
            for (key, qs) in &quests {
                w.strf(key, 24);
                w.u8(qs.status);
                w.u32(qs.count);
            }
        }
        frame_vec(M_FULL, w)
    }

    /// M_PARTY_STATE — one snapshot of every world player's party: the anchor,
    /// the members, the join requests and the invites, keyed by target. One
    /// broadcast per party_ver bump instead of a frame per member change; the
    /// client replaces its whole party table with it.
    fn encode_party_state(&self) -> Vec<u8> {
        let mut w = W::new();
        w.u16(self.sim.players.len() as u16);
        for p in &self.sim.players {
            w.u32(p.id);
            w.u32(p.party);
            // the anchor: the party id when a party exists, the player themself
            // when solo — the client folds invites/reqs against it
            w.u32(if p.party != 0 { p.party } else { p.id });
            w.u32(p.invites.len() as u32);
            for r in &p.invites {
                w.u32(*r);
            }
            w.u32(p.reqs.len() as u32);
            for r in &p.reqs {
                w.u32(*r);
            }
        }
        frame_vec(M_PARTY_STATE, w)
    }

    fn encode_full_for(&mut self, slot: u32, pid: u32) -> Vec<Vec<u8>> {
        let zone = self.sim.player(pid).map(|p| p.zone).unwrap_or(0);
        let mut out = self.encode_zone_bundle(zone);
        out.push(self.encode_self(pid));
        self.slot_zone.insert(slot, zone);
        out
    }

    // ----- per-tick entity update --------------------------------------------
    fn encode_ent_upd(&mut self) -> Vec<u8> {
        let mut w = W::new();
        w.u32(self.sim.players.len() as u32);
        for p in &self.sim.players {
            w.u32(p.id);
            w.strf(&p.name, 32);
            w.u8(p.cls as u8);
            w.u32(p.zone);
            w.u8(p.level.min(255) as u8);
            w.f32(p.x);
            w.f32(p.y);
            w.u16(p.hp.min(65535.0) as u16);
            w.u16(p.maxhp.min(65535.0) as u16);
            w.u16(p.mp.min(65535.0) as u16);
            w.u16(p.maxmp.min(65535.0) as u16);
            w.u32(p.gold);
            w.u32(p.xp);
            w.f32(p.facing);
            let mut flags: u8 = 0;
            if p.dead { flags |= 1; }
            if p.bot.is_some() { flags |= 2; }
            if p.gm { flags |= 4; }
            if p.combo > 1 { flags |= 8; }
            w.u8(flags);
            w.u32(p.target);
            let max_ench: u32 = p.eq.iter().map(|e| e.as_ref().map(|i| i.enchant).unwrap_or(0)).max().unwrap_or(0);
            w.u8(max_ench.min(255) as u8);
            // mounts & movement modes (79-byte player record: ... ench, mount,
            // running, anim)
            w.u8(p.mount);
            w.u8(p.running as u8);
            w.u8(p.anim);
            // ability cooldowns + party id: the client mirrors ab_cd for the
            // HUD countdown and party for the party panel
            for cd in &p.ab_cd {
                w.f32(*cd);
            }
            w.u32(p.party);
        }
        w.u32(self.sim.monsters.len() as u32);
        for m in &self.sim.monsters {
            w.u32(m.id);
            w.strf(&m.key, 24);
            w.u32(m.zone);
            w.f32(m.x);
            w.f32(m.y);
            w.u16(m.hp.min(65535.0) as u16);
            w.u16(m.maxhp.min(65535.0) as u16);
            w.u8(m.level.min(255) as u8);
            w.u8((m.size * 10.0).min(255.0) as u8);
            let mut flags: u8 = 0;
            if m.boss { flags |= 1; }
            if m.enraged { flags |= 2; }
            if m.ranged { flags |= 4; }
            if m.humanoid { flags |= 8; }
            w.u8(flags);
            w.u32(m.target);
        }
        w.u32(self.sim.projs.len() as u32);
        for pr in &self.sim.projs {
            w.f32(pr.x);
            w.f32(pr.y);
            w.u8(pr.is_monster as u8);
        }
        w.u32(self.sim.ground.len() as u32);
        for g in &self.sim.ground {
            w.u32(g.zone);
            w.f32(g.x);
            w.f32(g.y);
            encode_item(&g.item, &mut w);
        }
        w.u32(self.sim.buildings.len() as u32);
        for b in &self.sim.buildings {
            w.u32(b.zone);
            w.i32(b.x);
            w.i32(b.y);
            w.u8(b.kind as u8);
            w.u32(b.owner);
            w.u16(b.hp.min(65535.0) as u16);
        }
        // loot bags — dirty-flagged: the bag set is re-sent (full list) only
        // when it changed since the last encode; unchanged ticks cost one byte
        let fp: Vec<(u32, u16)> = self.sim.bags.iter().map(|b| (b.id, b.items.len() as u16)).collect();
        let dirty = fp != self.bag_fp;
        w.u8(dirty as u8);
        if dirty {
            w.u32(fp.len() as u32);
            for b in &self.sim.bags {
                w.u32(b.id);
                w.u32(b.zone);
                w.f32(b.x);
                w.f32(b.y);
                w.u8(b.kind);
                w.u16(b.items.len() as u16);
                for it in &b.items {
                    encode_item(it, &mut w);
                }
            }
            self.bag_fp = fp;
        }
        frame_vec(M_ENT_UPD, w)
    }

    fn tick(&mut self, clients: &HashMap<u32, Sender<WMsg>>) {
        self.tick_n += 1;
        self.sim.step();
        // events + entity update: only for clients that actually joined a
        // character — title/selection screens render no entities, so the
        // 20 Hz stream stays off idle sockets (a bare handshake alone used to
        // pull ~230 kB/s of entity data).
        for ev in self.sim.drain_events() {
            let mut p = Vec::new();
            ev.encode(&mut p);
            let mut f = Vec::new();
            encode_frame(M_EVT, &p, &mut f);
            match ev {
                // chat rides channels: route by channel instead of everyone
                SimEvent::Chat { from, text, chan, target, .. } => {
                    self.route_chat(clients, from, &text, chan, &target, &f);
                }
                _ => {
                    for (slot, tx) in clients {
                        if self.client_pid(*slot) != 0 {
                            let _ = tx.send(WMsg::Frame(f.clone()));
                        }
                    }
                }
            }
        }
        // party snapshot: broadcast only when the party/invite/request set
        // changed since the last broadcast (party_ver bumps on every change)
        if self.sim.party_ver != self.last_party_ver {
            self.last_party_ver = self.sim.party_ver;
            let f = self.encode_party_state();
            for (slot, tx) in clients {
                if self.client_pid(*slot) != 0 {
                    let _ = tx.send(WMsg::Frame(f.clone()));
                }
            }
        }
        // entity update
        let f = self.encode_ent_upd();
        for (slot, tx) in clients {
            if self.client_pid(*slot) != 0 {
                let _ = tx.send(WMsg::Frame(f.clone()));
            }
        }
        // zone follow + periodic self sync
        for (slot, tx) in clients {
            let pid = self.client_pid(*slot);
            if pid == 0 {
                continue;
            }
            let zone = self.sim.player(pid).map(|p| p.zone).unwrap_or(0);
            if self.slot_zone.get(slot).copied().unwrap_or(zone) != zone {
                self.slot_zone.insert(*slot, zone);
                for fb in self.encode_zone_bundle(zone) {
                    let _ = tx.send(WMsg::Frame(fb));
                }
            }
            if self.tick_n % 5 == 0 {
                let _ = tx.send(WMsg::Frame(self.encode_self(pid)));
            }
        }
    }

    fn autosave(&mut self) {
        let Some(saves) = &self.saves else { return };
        let mut n = 0u32;
        for p in self.sim.players.iter().filter(|p| p.bot.is_none()) {
            if let Some(cs) = self.sim.char_snapshot(p.id) {
                match saves.save(&cs) {
                    Ok(()) => n += 1,
                    Err(e) => eprintln!("[db] autosave {}: {e}", cs.name),
                }
            }
        }
        println!("[db] autosaved {n} character(s)");
    }
}

fn frame(out: &mut Vec<Vec<u8>>, id: u16, w: W) {
    let mut f = Vec::new();
    encode_frame(id, &w.b, &mut f);
    out.push(f);
}
fn frame_vec(id: u16, w: W) -> Vec<u8> {
    let mut f = Vec::new();
    encode_frame(id, &w.b, &mut f);
    f
}

// ---------------------------------------------------------------------------
// World loop
// ---------------------------------------------------------------------------
fn world_loop(world: Arc<Mutex<World>>, rx: Receiver<Inbound>) {
    let mut last = Instant::now();
    let mut next_autosave = last + Duration::from_secs(60);
    loop {
        loop {
            match rx.try_recv() {
                Ok((slot, id, payload)) => {
                    let mut g = world.lock().unwrap();
                    g.handle(slot, id, &payload);
                }
                Err(_) => break,
            }
        }
        let now = Instant::now();
        if now.duration_since(last) >= Duration::from_millis(TICK_MS) {
            last = now;
            let clients: HashMap<u32, Sender<WMsg>> = {
                let g = world.lock().unwrap();
                g.clients.clone()
            };
            let mut g = world.lock().unwrap();
            g.tick(&clients);
            drop(g);
            if now > next_autosave {
                let mut g = world.lock().unwrap();
                g.autosave();
                next_autosave = now + Duration::from_secs(60);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
}

// ---------------------------------------------------------------------------
// Client threads
// ---------------------------------------------------------------------------
/// Resolve the project base dir: cwd if it looks like the project root,
/// otherwise walk up from the exe location (target/debug/exe -> target ->
/// root). Makes the server work no matter which directory it is started
/// from (so aetheria.sqlite + web/dist are found consistently).
fn base_dir() -> std::path::PathBuf {
    let is_base = |p: &std::path::Path| {
        p.join("web/dist").is_dir() || p.join("game").is_dir()
    };
    if let Ok(cwd) = std::env::current_dir() {
        if is_base(&cwd) {
            return cwd;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut d = exe.parent().map(|p| p.to_path_buf());
        while let Some(p) = d {
            if is_base(&p) {
                return p;
            }
            d = p.parent().map(|p| p.to_path_buf());
        }
    }
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
}

fn find_web_root() -> Option<std::path::PathBuf> {
    let base = base_dir();
    let cands: Vec<Option<std::path::PathBuf>> = vec![
        std::env::var("AETHERIA_WEB").ok().map(std::path::PathBuf::from),
        Some("web/dist".into()),
        Some("web".into()),
        Some("targets/web/dist".into()),
        Some(base.join("web/dist")),
        Some(base.join("web")),
    ];
    for c in cands.into_iter().flatten() {
        if c.join("index.html").is_file() {
            return Some(c);
        }
    }
    None
}

fn serve_http(stream: &mut TcpStream, path: &str, root: &Option<std::path::PathBuf>) {
    let body = match root {
        Some(root) => {
            let rel = path.trim_start_matches('/');
            let rel = if rel.is_empty() { "index.html" } else { rel };
            let rel = rel.split('?').next().unwrap_or("");
            let safe = rel
                .split('/')
                .filter(|s| *s != ".." && *s != "" && *s != ".")
                .collect::<Vec<_>>()
                .join("/");
            let f = root.join(safe);
            if f.is_file() {
                std::fs::read(&f).unwrap_or_else(|_| b"404".to_vec())
            } else {
                format!(
                    "<h1>404</h1><p>{path} not found</p><p>Web client: <code>cargo build -p aetheria-web --target wasm32-unknown-unknown</code></p>"
                )
                .into_bytes()
            }
        }
        None => b"web/dist not found - build the web target first".to_vec(),
    };
    // Extension for the Content-Type. Dotless paths ("/" and friends) serve
    // index.html, so classify them as html — otherwise the browser sees
    // application/octet-stream and downloads the page instead of rendering it.
    let bare = path.split('?').next().unwrap_or("");
    let ext = if bare.contains('.') {
        bare.rsplit('.').next().unwrap_or("")
    } else {
        "html"
    };
    let ctype = match ext {
        "html" => "text/html",
        "js" => "text/javascript",
        "css" => "text/css",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "png" => "image/png",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

fn client_loop(stream: TcpStream, world: Arc<Mutex<World>>, in_tx: Sender<Inbound>, slot: u32, web_root: Option<std::path::PathBuf>) {
    let mut stream = stream;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    match ws::ws_upgrade(&mut stream) {
        Ok(()) => {}
        // Some(raw): the head parsed but carried no websocket key — a plain
        // HTTP request, so serve it from web\dist. None: a handshake/read
        // failure — the string is the error itself, so log it.
        Err((msg, raw)) => {
            if raw.is_some() {
                serve_http(&mut stream, &msg, &web_root);
            } else {
                eprintln!("[net] slot {slot}: handshake error: {msg}");
            }
            return;
        }
    }
    let (out_tx, out_rx) = mpsc::channel::<WMsg>();
    {
        let mut g = world.lock().unwrap();
        // clone: the read loop keeps a sender for the idle keepalive ping
        g.clients.insert(slot, out_tx.clone());
        // No boot push: the socket-open list request (send_socket_open) is the
        // one source of the list — the server-pushed legacy every-character
        // list leaked every account's characters onto the selection screen
        // when a kicked client reconnected.
    }
    let writer_stream = stream.try_clone().unwrap();
    let writer = thread::spawn(move || {
        let mut s = writer_stream;
        for m in out_rx {
            match m {
                WMsg::Frame(f) => {
                    if ws::ws_write(&mut s, 0x2, &f).is_err() {
                        break;
                    }
                }
                WMsg::Ping => {
                    if ws::ws_write(&mut s, 0x9, &[]).is_err() {
                        break;
                    }
                }
                WMsg::Close => {
                    // closing one duplicated handle closes the whole
                    // connection, so the client's read side sees a clean
                    // EOF immediately and the read loop below exits
                    let _ = s.shutdown(std::net::Shutdown::Both);
                    break;
                }
            }
        }
    });
    let mut rxbuf = Vec::new();
    'read: loop {
        let data = match ws::ws_read(&mut stream, &mut rxbuf) {
            Ok(d) => d,
            Err(e) => {
                if e.contains("ws-read-timeout") || e.contains("timed out") || e.contains("10060") {
                    // Idle keepalive: ping instead of tearing the connection
                    // down (see WMsg::Ping). Windows reports the read timeout
                    // as os error 10060 — match every spelling.
                    let _ = out_tx.send(WMsg::Ping);
                    continue 'read;
                }
                eprintln!("[net] slot {slot}: {e}");
                break 'read;
            }
        };
        let mut off = 0;
        while let Some((id, len)) = peek_frame(&data[off..]) {
            let payload = data[off + 4..off + 4 + len].to_vec();
            if in_tx.send((slot, id, payload)).is_err() {
                break 'read;
            }
            off += 4 + len;
        }
    }
    let _ = in_tx.send((slot, M_DISCONNECT, Vec::new()));
    let _ = writer.join();
}

// ---------------------------------------------------------------------------
fn main() {
    println!("=================================================");
    println!("  AETHERIA ONLINE — Lumenforge engine server");
    println!("=================================================");
    let sim = WorldSim::new(0xA353, "Aetheria");
    let base = base_dir();
    let db_path = base.join("aetheria.sqlite").to_string_lossy().into_owned();
    let saves = match SaveSystem::open(&sim.world_name, &db_path) {
        Ok(s) => {
            let n = s.list().map(|v| v.len()).unwrap_or(0);
            println!("[db] SQLite OK — {n} saved character(s)");
            Some(s)
        }
        Err(e) => {
            eprintln!("[db] SQLite unavailable ({e}) — persistence off");
            None
        }
    };
    let world = Arc::new(Mutex::new(World {
        sim,
        saves,
        world_version: 0,
        clients: HashMap::new(),
        slot_zone: HashMap::new(),
        slot_account: HashMap::new(),
        bag_fp: Vec::new(),
        last_party_ver: 0,
        tick_n: 0,
    }));
    let listener = TcpListener::bind(("0.0.0.0", PORT)).unwrap_or_else(|e| {
        eprintln!("[net] bind :{PORT} failed: {e}");
        std::process::exit(1);
    });
    println!("[net] WebSocket + HTTP on http://localhost:{PORT}");
    let (in_tx, in_rx) = mpsc::channel::<Inbound>();
    let wworld = world.clone();
    let _wt = thread::spawn(move || world_loop(wworld, in_rx));
    let web_root = find_web_root();
    if let Some(r) = &web_root {
        println!("[web] serving {} as /", r.display());
    } else {
        println!("[web] web/dist not found — desktop client unaffected");
    }
    let mut slots: u32 = 1;
    for st in listener.incoming() {
        let Ok(stream) = st else { continue };
        let _ = stream.set_nodelay(true);
        let w = world.clone();
        let itx = in_tx.clone();
        let slot = slots;
        slots += 1;
        let wr = web_root.clone();
        thread::spawn(move || client_loop(stream, w, itx, slot, wr));
    }
}

// ---------------------------------------------------------------------------
// Tests: the saved-character list is scoped to the signed-in account
// ---------------------------------------------------------------------------
// M_CREA_LIST must only ever contain the characters of the account bound to
// the requesting slot. These drive World::handle() directly — the same entry
// point world_loop dispatches — against a throwaway SQLite database, with one
// mpsc channel collecting every frame the server sends so the wire replies
// decode exactly like a client sees them.
#[cfg(test)]
mod tests {
    use super::*;
    use lf_game::save::CharSave;
    use std::sync::mpsc;

    struct Harness {
        world: World,
        rx: mpsc::Receiver<WMsg>,
    }

    impl Harness {
        /// A World on a throwaway database, slots 1..=6 pre-registered as
        /// senders into one shared channel (every frame lands in order).
        fn new(tag: &str) -> Harness {
            let sim = WorldSim::new(0xA353, "Aetheria");
            let path = std::env::temp_dir().join(format!("aetheria_scope_{tag}.sqlite"));
            let _ = std::fs::remove_file(&path);
            let saves = SaveSystem::open(&sim.world_name, path.to_str().unwrap()).ok();
            let (tx, rx) = mpsc::channel::<WMsg>();
            let mut world = World {
                sim,
                saves,
                world_version: 0,
                clients: HashMap::new(),
                slot_account: HashMap::new(),
                slot_zone: HashMap::new(),
                bag_fp: Vec::new(),
                last_party_ver: 0,
                tick_n: 0,
            };
            for slot in [1u32, 2, 3, 4, 5, 6] {
                world.clients.insert(slot, tx.clone());
            }
            Harness { world, rx }
        }

        fn send(&mut self, slot: u32, id: u16, payload: Vec<u8>) {
            self.world.handle(slot, id, &payload);
        }

        /// Everything sent since the last drain, as (msg id, frame body).
        fn drain(&mut self) -> Vec<(u16, Vec<u8>)> {
            let mut out = Vec::new();
            while let Ok(m) = self.rx.try_recv() {
                match m {
                    WMsg::Frame(f) => {
                        let id = u16::from_le_bytes([f[0], f[1]]);
                        let len = u16::from_le_bytes([f[2], f[3]]) as usize;
                        let end = (4 + len).min(f.len());
                        out.push((id, f[4..end].to_vec()));
                    }
                    WMsg::Close => out.push((u16::MAX, Vec::new())),
                    WMsg::Ping => {}
                }
            }
            out
        }

        /// The names in every M_CREA_LIST frame since the last drain.
        fn lists(&mut self) -> Vec<Vec<String>> {
            let mut out = Vec::new();
            for (id, body) in self.drain() {
                if id != M_CREA_LIST || body.len() < 5 {
                    continue;
                }
                let count = u32::from_le_bytes(body[1..5].try_into().unwrap()) as usize;
                let mut off = 5;
                let mut names = Vec::new();
                for _ in 0..count {
                    // per character: pid u32, name strf(32), cls, race, level,
                    // gm u8 each, xp u32, gold u32
                    let raw = &body[off + 4..off + 36];
                    let owned = String::from_utf8_lossy(raw);
                    let name = owned.split('\0').next().unwrap_or("");
                    names.push(name.to_string());
                    off += 4 + 32 + 4 + 4 + 4;
                }
                out.push(names);
            }
            out
        }

        /// (ok, code) of the first M_AUTH_RESULT since the last drain.
        fn auth_result(&mut self) -> Option<(bool, u8)> {
            self.drain().into_iter().find_map(|(id, body)| {
                if id != M_AUTH_RESULT || body.len() < 3 {
                    return None;
                }
                Some((body[1] == 1, body[2]))
            })
        }

        /// Chat lines in every M_EVT frame since the last drain:
        /// (from, text, chan, target).
        fn chats(&mut self) -> Vec<(u32, String, u8, String)> {
            let mut out = Vec::new();
            for (id, body) in self.drain() {
                if id != M_EVT {
                    continue;
                }
                if let Some(SimEvent::Chat { from, text, chan, target }) = SimEvent::decode(&body) {
                    out.push((from, text, chan, target));
                }
            }
            out
        }
    }

    fn auth_payload(user: &str, pass: &str) -> Vec<u8> {
        let mut w = W::new();
        w.u8(0);
        w.strf(user, 24);
        w.strf(pass, 32);
        w.strf(pass, 32); // confirm field (register; login ignores it)
        w.into_vec()
    }

    fn sel_payload() -> Vec<u8> {
        let mut w = W::new();
        w.u8(0);
        w.u32(0);
        w.u32(0);
        w.into_vec()
    }

    fn crea_payload(name: &str) -> Vec<u8> {
        let mut w = W::new();
        w.u8(0);
        w.strf(name, 32);
        w.u8(0); // class
        w.u8(0); // race
        w.u16(1); // level
        w.u8(0); // gm
        for _ in 0..9 {
            w.u16(50); // creation stats — derived server-side
        }
        w.into_vec()
    }

    fn del_payload(name: &str) -> Vec<u8> {
        let mut w = W::new();
        w.u8(0);
        w.strf(name, 32);
        w.into_vec()
    }

    /// Seed a character row directly — a character saved before the account
    /// system existed (owner = ''), the legacy every-character dump fodder.
    fn seed_unowned(h: &mut Harness, name: &str) {
        let mut cs = CharSave::default();
        cs.world = "Aetheria".to_string();
        cs.name = name.to_string();
        let saves = h.world.saves.as_ref().unwrap();
        saves.save(&cs).expect("seed save");
    }

    #[test]
    fn accountless_socket_gets_an_empty_list() {
        let mut h = Harness::new("accountless");
        // Legacy characters with no owner: the pre-account-system dump fodder
        seed_unowned(&mut h, "legacyhero");
        seed_unowned(&mut h, "legacytwo");
        // An account-less socket asks for the saved-character list: it must
        // get an empty list, not every character in the database
        h.send(1, M_CREA_SEL, sel_payload());
        assert_eq!(h.lists(), vec![Vec::<String>::new()], "account-less list must be empty");
    }

    #[test]
    fn blank_login_binds_no_account() {
        let mut h = Harness::new("blank");
        seed_unowned(&mut h, "legacyhero");
        // Blank username: rejected by name_ok (3..=20 chars, [A-Za-z0-9-_])
        h.send(1, M_LOGIN, auth_payload("", ""));
        let (ok, code) = h.auth_result().unwrap();
        assert!(!ok, "blank username must not sign in");
        assert_eq!(code, AUTH_BAD_NAME);
        // The socket still has no account: the list stays empty
        h.send(1, M_CREA_SEL, sel_payload());
        assert_eq!(h.lists(), vec![Vec::<String>::new()], "blank-name socket must list nothing");
    }

    #[test]
    fn character_lists_are_scoped_per_account() {
        let mut h = Harness::new("scoped");
        seed_unowned(&mut h, "legacyhero");
        // alice: register, create her character, list
        h.send(1, M_REGISTER, auth_payload("alice", "s3cret!"));
        assert!(h.auth_result().unwrap().0);
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.drain();
        h.send(1, M_CREA_SEL, sel_payload());
        assert_eq!(h.lists(), vec![vec!["alicechar".to_string()]]);
        // bob: his own list shows only his own character
        h.send(2, M_REGISTER, auth_payload("bob", "hunter!"));
        assert!(h.auth_result().unwrap().0);
        h.send(2, M_CREA_REQ, crea_payload("bobchar"));
        h.drain();
        h.send(2, M_CREA_SEL, sel_payload());
        assert_eq!(h.lists(), vec![vec!["bobchar".to_string()]]);
        // LOGOUT unbinds the slot: the list goes empty again
        h.send(2, M_LOGOUT, vec![]);
        h.send(2, M_CREA_SEL, sel_payload());
        assert_eq!(h.lists(), vec![Vec::<String>::new()], "post-logout list must be empty");
        // Wrong password: no binding, empty list
        h.send(2, M_LOGIN, auth_payload("bob", "wrongpw"));
        let (ok, code) = h.auth_result().unwrap();
        assert!(!ok);
        assert_eq!(code, AUTH_BAD_PASSWORD);
        h.send(2, M_CREA_SEL, sel_payload());
        assert_eq!(h.lists(), vec![Vec::<String>::new()], "wrong-password socket must list nothing");
    }

    #[test]
    fn case_variant_sign_in_keeps_the_scope() {
        let mut h = Harness::new("case");
        // alice registers and creates her character
        h.send(1, M_REGISTER, auth_payload("alice", "s3cret!"));
        assert!(h.auth_result().unwrap().0);
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.drain();
        // Sign in with a different spelling of the same account (NOCASE
        // lookup): the binding stores the account's own spelling, so the
        // list still resolves to alice's character, not an empty one
        h.send(2, M_LOGIN, auth_payload("ALICE", "s3cret!"));
        let (ok, _) = h.auth_result().unwrap();
        assert!(ok, "case-variant sign-in must resolve");
        h.send(2, M_CREA_SEL, sel_payload());
        assert_eq!(h.lists(), vec![vec!["alicechar".to_string()]]);
    }

    #[test]
    fn cross_account_join_and_delete_are_refused() {
        let mut h = Harness::new("cross");
        // alice: register + alicechar
        h.send(1, M_REGISTER, auth_payload("alice", "s3cret!"));
        assert!(h.auth_result().unwrap().0);
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.drain();
        // bob: register + bobchar
        h.send(2, M_REGISTER, auth_payload("bob", "hunter!"));
        assert!(h.auth_result().unwrap().0);
        h.send(2, M_CREA_REQ, crea_payload("bobchar"));
        h.drain();
        // bob tries to create alice's character: a taken name is a form
        // error — M_CREA_ERR beside the name input, not a fatal disconnect
        h.send(2, M_CREA_REQ, crea_payload("alicechar"));
        let frames = h.drain();
        assert!(
            frames.iter().any(|(id, _)| *id == M_CREA_ERR),
            "cross-account join must reply M_CREA_ERR"
        );
        // bob tries to delete it: refused; the refresh shows only bob's own
        h.send(2, M_CREA_DEL, del_payload("alicechar"));
        let lists = h.lists();
        assert_eq!(lists.last(), Some(&vec!["bobchar".to_string()]));
        // alicechar survived: alice still lists it
        h.send(1, M_CREA_SEL, sel_payload());
        assert_eq!(h.lists(), vec![vec!["alicechar".to_string()]]);
    }

    #[test]
    fn second_sign_in_kicks_only_the_older_slot() {
        let mut h = Harness::new("kick");
        // alice registers on slot 1 and puts her character in the world
        h.send(1, M_REGISTER, auth_payload("alice", "s3cret!"));
        assert!(h.auth_result().unwrap().0);
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.drain();
        // slot 2 signs into the same account: the older slot must be the one
        // kicked (M_KICK + socket close) — the new slot keeps the account and
        // still lists its own character
        h.send(2, M_LOGIN, auth_payload("alice", "s3cret!"));
        let frames = h.drain();
        assert_eq!(
            frames.iter().find(|(id, _)| *id == M_AUTH_RESULT).map(|(_, b)| b[1] == 1),
            Some(true),
            "the second sign-in must land"
        );
        assert!(
            frames.iter().any(|(id, _)| *id == M_KICK),
            "the older slot must receive M_KICK"
        );
        assert!(
            frames.iter().any(|(id, _)| *id == u16::MAX),
            "the older slot's socket must be closed"
        );
        h.send(2, M_CREA_SEL, sel_payload());
        assert_eq!(h.lists(), vec![vec!["alicechar".to_string()]]);
        // The kicked client's session resume — a fresh socket re-authing the
        // same account — is itself the newest sign-in: it takes the account
        // over and kicks the slot that signed in after it. This is the server
        // half of the contract the clients rely on: the kicked client shows
        // the kick screen instead of resuming, so the resume never fires.
        h.send(3, M_LOGIN, auth_payload("alice", "s3cret!"));
        let frames = h.drain();
        assert_eq!(
            frames.iter().find(|(id, _)| *id == M_AUTH_RESULT).map(|(_, b)| b[1] == 1),
            Some(true),
            "the resumed sign-in must land"
        );
        assert!(
            frames.iter().any(|(id, _)| *id == M_KICK),
            "the resumed slot must kick the newer slot"
        );
    }

    /// The whole kill-pile pipeline end to end: a GM-spawned bot dies → its
    /// gear piles into a LootBag at its feet → the next ENT_UPD carries the
    /// bag section (dirty flag) → the client's copy gains it → right-clicking
    /// the corpse opens the loot panel. Without that ride a corpse loots
    /// nothing — the panel never pops.
    #[test]
    fn kill_pile_rides_the_ent_upd_and_opens_on_rmb() {
        use lf_game::client::{Client, Scene};

        let mut h = Harness::new("killpile");
        // slot 1 joins a GM character (the killer)
        h.send(1, M_CREA_REQ, crea_payload_gm("hero"));
        h.drain();
        // GM-spawn a bot (default persona): it lands at the save point with
        // a weapon, armor and three potions
        let mut w = W::new();
        w.u8(0); // mode: default persona
        w.strf("", 20); // name: random
        w.u8(255); // cls: random
        w.u8(255); // style: random
        w.u16(0); // level: random
        h.send(1, M_GM_SPAWN_BOT, w.into_vec());
        h.drain();
        // tick #1: the queued spawn action lands
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        h.drain();
        // find the bot + the hero and kill the bot (killer = the hero)
        let (bot_id, hero_id) = {
            let mut bot_id = 0;
            let mut hero_id = 0;
            for p in &h.world.sim.players {
                if p.bot.is_some() {
                    bot_id = p.id;
                }
                if p.net_slot == 1 {
                    hero_id = p.id;
                }
            }
            (bot_id, hero_id)
        };
        assert!(bot_id != 0 && hero_id != 0, "hero + bot must be in the world");
        let nb0 = h.world.sim.bags.len(); // the per-zone treasure chests
        h.world.sim.kill_player(bot_id, hero_id);
        assert_eq!(h.world.sim.bags.len(), nb0 + 1, "the kill must pile into one LootBag");
        let (pile_x, pile_y, pile_items) = {
            let pile = h.world.sim.bags.last().unwrap();
            (pile.x, pile.y, pile.items.len())
        };
        assert_eq!(pile_items, 5, "weapon + armor + three potions");
        // tick #2: the entity update must carry the fresh kill pile
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        let ent = h
            .drain()
            .into_iter()
            .find(|(id, _)| *id == M_ENT_UPD)
            .expect("an ENT_UPD frame must ride the tick");
        // walk the ENT_UPD payload to the bag section: players, monsters,
        // projectiles, ground items, buildings, then the dirty flag + list
        let mut r = R::new(&ent.1);
        for _ in 0..r.u32() {
            // player record
            r.u32(); r.strf(32); r.u8(); r.u32(); r.u8(); r.f32(); r.f32();
            r.u16(); r.u16(); r.u16(); r.u16(); r.u32(); r.u32(); r.f32(); r.u8(); r.u32(); r.u8(); r.u8(); r.u8(); r.u8();
            r.f32(); r.f32(); r.f32(); r.u32(); // ab_cd[3] + party
        }
        for _ in 0..r.u32() {
            // monster record
            r.u32(); r.strf(24); r.u32(); r.f32(); r.f32(); r.u16(); r.u16(); r.u8(); r.u8(); r.u8(); r.u32();
        }
        for _ in 0..r.u32() {
            r.f32(); r.f32(); r.u8(); // projectiles
        }
        for _ in 0..r.u32() {
            r.u32(); r.f32(); r.f32(); // ground items
            lf_net::decode_item(&mut r);
        }
        for _ in 0..r.u32() {
            r.u32(); r.i32(); r.i32(); r.u8(); r.u32(); r.u16(); // buildings
        }
        let bags_dirty = r.u8() != 0;
        let nb = r.u32();
        assert!(bags_dirty, "the fresh kill pile must ride the dirty flag");
        assert_eq!(nb as usize, h.world.sim.bags.len(), "the full bag list rides the update");
        // the client's copy: the ENT_UPD frame repopulates the bags, and RMB
        // next to the corpse (the pile sits at the bot's feet) opens the panel
        let mut c = Client::default();
        c.me = hero_id;
        c.scene = Scene::World;
        c.apply(M_ENT_UPD, &ent.1);
        assert_eq!(c.bags.len(), h.world.sim.bags.len(), "the client must see every bag");
        // stand on the corpse
        let i = c.players.iter().position(|p| p.id == hero_id).unwrap();
        c.players[i].x = pile_x;
        c.players[i].y = pile_y;
        c.rmb_edge = true;
        c.update(1.0 / 60.0);
        assert_eq!(c.panel, 10, "RMB on the corpse must open the loot panel");
    }

    #[test]
    fn world_logout_drops_the_character_and_refreshes_the_list() {
        let mut h = Harness::new("worldlogout");
        // alice registers and puts her character in the world
        h.send(1, M_REGISTER, auth_payload("alice", "s3cret!"));
        assert!(h.auth_result().unwrap().0);
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.drain();
        assert!(
            h.world.sim.players.iter().any(|p| p.net_slot == 1),
            "the character must be in the world"
        );
        // options-menu LOG OUT (M_LOGOUT sub 1): the entity is saved + dropped,
        // the account binding survives, and the list reply comes back
        h.send(1, M_LOGOUT, vec![1]);
        assert!(
            !h.world.sim.players.iter().any(|p| p.net_slot == 1),
            "world logout must drop the character from the world"
        );
        assert!(
            h.world.slot_account.contains_key(&1),
            "world logout must keep the account binding"
        );
        assert_eq!(h.lists(), vec![vec!["alicechar".to_string()]]);
        // re-join: a fresh spawn (the old entity is gone, the save survived)
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.drain();
        assert!(
            h.world.sim.players.iter().any(|p| p.net_slot == 1),
            "re-join must spawn the character fresh"
        );
    }

    fn crea_payload_gm(name: &str) -> Vec<u8> {
        let mut w = W::new();
        w.u8(0);
        w.strf(name, 32);
        w.u8(0); // class
        w.u8(0); // race
        w.u16(1); // level
        w.u8(1); // gm
        for _ in 0..9 {
            w.u16(50); // creation stats — derived server-side
        }
        w.into_vec()
    }

    /// the party snapshot rides a dirty flag: sent on every join and on every
    /// party_ver bump (invite, answer, leave) — never on an idle tick
    #[test]
    fn party_state_broadcasts_on_changes_and_not_on_idle_ticks() {
        let mut h = Harness::new("partystate");
        h.send(1, M_CREA_REQ, crea_payload_gm("anker"));
        h.send(1, M_LOGIN, auth_payload("anker", "anker@pass1"));
        h.send(1, M_CREA_SEL, sel_payload());
        let mut n = 0;
        for (id, _) in h.drain() {
            if id == M_PARTY_STATE {
                n += 1;
            }
        }
        assert_eq!(n, 1, "the join carries the party snapshot");
        // idle ticks carry nothing
        for _ in 0..3 {
            let clients = h.world.clients.clone();
            h.world.tick(&clients);
        }
        let idle = h.drain();
        assert!(idle.iter().all(|(id, _)| *id != M_PARTY_STATE), "idle ticks carry no snapshot");
        // a second character joins in the same zone as anker
        h.send(2, M_CREA_REQ, crea_payload_gm("bracket"));
        h.send(2, M_LOGIN, auth_payload("bracket", "bracket@pass1"));
        h.send(2, M_CREA_SEL, sel_payload());
        let mut n2 = 0;
        for (id, _) in h.drain() {
            if id == M_PARTY_STATE {
                n2 += 1;
            }
        }
        assert_eq!(n2, 1, "the second join carries the snapshot too");
        // anker invites bracket (same zone, 2 tiles apart)
        let anker = h.world.sim.players.iter().find(|p| p.name == "anker").unwrap().id;
        let bracket = h.world.sim.players.iter().find(|p| p.name == "bracket").unwrap().id;
        let (zone, ax, ay) = {
            let p = h.world.sim.player(anker).unwrap();
            (p.zone, p.x, p.y)
        };
        {
            let pb = h.world.sim.player_mut(bracket).unwrap();
            pb.zone = zone;
            pb.x = ax + 2.0;
            pb.y = ay;
        }
        let mut w = W::new();
        w.u32(bracket);
        h.send(1, M_PARTY_INVITE, w.into_vec());
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        let mut found: Option<Vec<u8>> = None;
        for (id, p) in h.drain() {
            if id == M_PARTY_STATE {
                found = Some(p);
            }
        }
        let p = found.expect("the invite bumped party_ver -> one snapshot");
        let mut r = R::new(&p);
        let cnt = r.u16();
        assert_eq!(cnt, 2, "both players are in the snapshot");
        for _ in 0..cnt {
            let _id = r.u32();
            let _party = r.u32();
            let _anchor = r.u32();
            let ninv = r.u32();
            for _ in 0..ninv {
                let _r = r.u32();
            }
            let nreq = r.u32();
            for _ in 0..nreq {
                let _r = r.u32();
            }
        }
        // one more idle tick: still nothing
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        let after = h.drain();
        assert!(after.iter().all(|(id, _)| *id != M_PARTY_STATE), "an unchanged set re-broadcasts nothing");
    }

    /// kick + leader-only answers: the leader drops a member (member goes
    /// solo), a member's kick is refused, a request aimed at a member rides
    /// the leader's list, and only the leader's answer folds the requester in
    #[test]
    fn party_kick_and_leader_only_answers() {
        let mut h = Harness::new("partykick");
        h.send(1, M_CREA_REQ, crea_payload_gm("anker"));
        h.send(1, M_LOGIN, auth_payload("anker", "anker@pass1"));
        h.send(1, M_CREA_SEL, sel_payload());
        h.send(2, M_CREA_REQ, crea_payload_gm("bracket"));
        h.send(2, M_LOGIN, auth_payload("bracket", "bracket@pass1"));
        h.send(2, M_CREA_SEL, sel_payload());
        h.send(3, M_CREA_REQ, crea_payload_gm("bolt"));
        h.send(3, M_LOGIN, auth_payload("bolt", "bolt@pass1"));
        h.send(3, M_CREA_SEL, sel_payload());
        h.drain(); // the three join snapshots
        let anker = h.world.sim.players.iter().find(|p| p.name == "anker").unwrap().id;
        let bracket = h.world.sim.players.iter().find(|p| p.name == "bracket").unwrap().id;
        let bolt = h.world.sim.players.iter().find(|p| p.name == "bolt").unwrap().id;
        let (zone, ax, ay) = {
            let p = h.world.sim.player(anker).unwrap();
            (p.zone, p.x, p.y)
        };
        {
            let pb = h.world.sim.player_mut(bracket).unwrap();
            pb.zone = zone;
            pb.x = ax + 2.0;
            pb.y = ay;
        }
        // anker invites bracket; bracket accepts — anker leads the party
        let mut w = W::new();
        w.u32(bracket);
        h.send(1, M_PARTY_INVITE, w.into_vec());
        let mut w = W::new();
        w.u32(anker);
        w.u8(1);
        h.send(2, M_PARTY_INV_RES, w.into_vec());
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        assert_eq!(h.world.sim.player(anker).unwrap().party, anker, "the leader anchors the party");
        assert_eq!(h.world.sim.player(bracket).unwrap().party, anker, "the invitee joined");
        // bolt asks bracket (a member) for a spot: the request rides the leader
        let mut w = W::new();
        w.u32(bracket);
        h.send(3, M_PARTY_REQ, w.into_vec());
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        assert!(
            h.world.sim.player(anker).unwrap().reqs.contains(&bolt),
            "the request rides the leader's list, not the member's"
        );
        // a member answering a request does nothing (only the leader answers)
        let mut w = W::new();
        w.u32(bolt);
        w.u8(1);
        h.send(2, M_PARTY_RES, w.into_vec());
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        assert_eq!(h.world.sim.player(bolt).unwrap().party, 0, "a member's answer is refused");
        // the leader answers: bolt joins the party
        let mut w = W::new();
        w.u32(bolt);
        w.u8(1);
        h.send(1, M_PARTY_RES, w.into_vec());
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        assert_eq!(h.world.sim.player(bolt).unwrap().party, anker, "the leader's answer folds the requester in");
        // a member cannot kick: bracket tries to kick anker
        let mut w = W::new();
        w.u32(anker);
        h.send(2, M_PARTY_KICK, w.into_vec());
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        assert_eq!(h.world.sim.player(anker).unwrap().party, anker, "a member's kick does nothing");
        // the leader kicks the member: bracket goes solo
        let mut w = W::new();
        w.u32(bracket);
        h.send(1, M_PARTY_KICK, w.into_vec());
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        assert_eq!(h.world.sim.player(bracket).unwrap().party, 0, "the leader's kick drops the member");
    }

    /// friends: adding an online player's character replies the social snapshot
    /// (account, online flag, char name); DEL removes it
    #[test]
    fn friend_add_rides_the_social_snapshot() {
        let mut h = Harness::new("friends");
        h.send(1, M_REGISTER, auth_payload("alice", "s3cret!"));
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.send(2, M_REGISTER, auth_payload("bob", "hunter!"));
        h.send(2, M_CREA_REQ, crea_payload("bobchar"));
        h.drain();
        // alice adds bob's character (bob's pid) to her friends
        let bob_pid = h.world.sim.players.iter().find(|p| p.name == "bobchar").unwrap().id;
        let mut w = W::new();
        w.u32(bob_pid);
        h.send(1, M_FRIEND_ADD, w.into_vec());
        let mut found: Option<Vec<u8>> = None;
        for (id, p) in h.drain() {
            if id == M_SOCIAL_STATE {
                found = Some(p);
            }
        }
        let p = found.expect("M_FRIEND_ADD must reply with the social snapshot");
        let mut r = R::new(&p);
        assert_eq!(r.u16(), 1, "one friend");
        assert_eq!(r.strf(24), "bob");
        assert_eq!(r.u8(), 1, "bob is online");
        assert_eq!(r.strf(32), "bobchar");
        assert_eq!(r.u16(), 0, "no blocks");
        // DEL removes: the snapshot comes back empty
        let mut w = W::new();
        w.strf("bob", 24);
        h.send(1, M_FRIEND_DEL, w.into_vec());
        let mut found: Option<Vec<u8>> = None;
        for (id, p) in h.drain() {
            if id == M_SOCIAL_STATE {
                found = Some(p);
            }
        }
        let p = found.expect("M_FRIEND_DEL must reply with the social snapshot");
        let mut r = R::new(&p);
        assert_eq!(r.u16(), 0, "the friend is gone");
    }

    /// friends by name: typing a character name adds its owning account —
    /// online or offline, any distance; re-adds dedupe; self-adds and
    /// unknown names refuse with a system notice
    #[test]
    fn friend_add_name_resolves_the_character_owner() {
        let mut h = Harness::new("fname");
        h.send(1, M_REGISTER, auth_payload("alice", "s3cret!"));
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.send(2, M_REGISTER, auth_payload("bob", "hunter!"));
        h.send(2, M_CREA_REQ, crea_payload("bobchar"));
        h.drain();
        // alice adds bob by typing his character name: the account resolves
        // from the save database — no pid, no distance, no proximity needed
        let mut w = W::new();
        w.strf("bobchar", 32);
        h.send(1, M_FRIEND_ADD_NAME, w.into_vec());
        let mut found: Option<Vec<u8>> = None;
        for (id, p) in h.drain() {
            if id == M_SOCIAL_STATE {
                found = Some(p);
            }
        }
        let p = found.expect("M_FRIEND_ADD_NAME must reply with the social snapshot");
        let mut r = R::new(&p);
        assert_eq!(r.u16(), 1, "one friend");
        assert_eq!(r.strf(24), "bob");
        assert_eq!(r.u8(), 1, "bob is online");
        assert_eq!(r.strf(32), "bobchar");
        // the same name again: no duplicate friend row
        let mut w = W::new();
        w.strf("bobchar", 32);
        h.send(1, M_FRIEND_ADD_NAME, w.into_vec());
        let mut found: Option<Vec<u8>> = None;
        for (id, p) in h.drain() {
            if id == M_SOCIAL_STATE {
                found = Some(p);
            }
        }
        let p = found.expect("the re-add replies the snapshot too");
        let mut r = R::new(&p);
        assert_eq!(r.u16(), 1, "no duplicate friend row");
        // bob's character leaves the world: the name still resolves (offline)
        let bob_pid = h.world.sim.players.iter().find(|p| p.name == "bobchar").unwrap().id;
        h.world.sim.remove_player(bob_pid);
        let mut w = W::new();
        w.strf("bobchar", 32);
        h.send(1, M_FRIEND_ADD_NAME, w.into_vec());
        let mut found: Option<Vec<u8>> = None;
        for (id, p) in h.drain() {
            if id == M_SOCIAL_STATE {
                found = Some(p);
            }
        }
        let p = found.expect("the offline add replies the snapshot too");
        let mut r = R::new(&p);
        assert_eq!(r.u16(), 1, "still one friend");
        assert_eq!(r.strf(24), "bob");
        assert_eq!(r.u8(), 0, "bob shows offline now");
        // refusals: your own character, and a name nobody saved
        let mut w = W::new();
        w.strf("alicechar", 32);
        h.send(1, M_FRIEND_ADD_NAME, w.into_vec());
        let mut w = W::new();
        w.strf("nobody", 32);
        h.send(1, M_FRIEND_ADD_NAME, w.into_vec());
        let refusals = h
            .drain()
            .into_iter()
            .filter(|(id, body)| *id == M_EVT && matches!(SimEvent::decode(body), Some(SimEvent::System { .. })))
            .count();
        assert_eq!(refusals, 2, "self-add + unknown name each refuse once");
    }

    /// private messages: a live PM to an online character routes to them; a PM
    /// to an offline target is stored and delivered on their next join
    #[test]
    fn private_messages_route_live_and_store_offline() {
        let mut h = Harness::new("pms");
        h.send(1, M_REGISTER, auth_payload("alice", "s3cret!"));
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.send(2, M_REGISTER, auth_payload("bob", "hunter!"));
        h.drain();
        // alice PMs bob's account while bob is offline -> stored as a PM
        let mut w = W::new();
        w.u8(CHAT_PRIVATE);
        w.strf("bob", 24);
        w.bytes(b"hey bob");
        h.send(1, M_CHAT, w.into_vec());
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        // alice sees her own line; the PM is stored for bob
        let chats = h.chats();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].2, CHAT_PRIVATE);
        assert_eq!(chats[0].3, "bob"); // the PM's target rides the event
        let pms = h.world.saves.as_ref().unwrap().unread_pms("bob");
        assert_eq!(pms.len(), 1);
        assert_eq!(pms[0].2, "hey bob");
        // bob joins: the PM rides his join as a chat event
        h.send(2, M_CREA_REQ, crea_payload("bobchar"));
        let chats = h.chats();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].1, "hey bob");
        assert_eq!(chats[0].3, "alicechar"); // the sender's name
        assert!(
            h.world.saves.as_ref().unwrap().unread_pms("bob").is_empty(),
            "delivered PMs are marked read"
        );
    }

    /// blocks cut communication: a blocked sender's global chat doesn't reach
    /// the blocker, and the blocked sender's party invites are refused
    #[test]
    fn blocks_cut_chat_and_party_invites() {
        let mut h = Harness::new("blocks");
        h.send(1, M_REGISTER, auth_payload("alice", "s3cret!"));
        h.send(1, M_CREA_REQ, crea_payload("alicechar"));
        h.send(2, M_REGISTER, auth_payload("bob", "hunter!"));
        h.send(2, M_CREA_REQ, crea_payload("bobchar"));
        h.drain();
        // bob blocks alice
        let alice_pid = h.world.sim.players.iter().find(|p| p.name == "alicechar").unwrap().id;
        let mut w = W::new();
        w.u32(alice_pid);
        h.send(2, M_BLOCK_ADD, w.into_vec());
        h.drain();
        // alice chats globally: bob has her blocked -> he gets nothing, alice
        // still sees her own line
        let mut w = W::new();
        w.u8(CHAT_GLOBAL);
        w.bytes(b"hi bob");
        h.send(1, M_CHAT, w.into_vec());
        let clients = h.world.clients.clone();
        h.world.tick(&clients);
        let chats = h.chats();
        assert_eq!(chats.len(), 1, "only alice's own line survives the block");
        // alice invites bob: bob has alice blocked -> the invite never lands
        let bob_pid = h.world.sim.players.iter().find(|p| p.name == "bobchar").unwrap().id;
        let mut w = W::new();
        w.u32(bob_pid);
        h.send(1, M_PARTY_INVITE, w.into_vec());
        assert!(
            h.world.sim.player(alice_pid).unwrap().invites.is_empty(),
            "the blocked invite never lands"
        );
        assert!(
            h.drain()
                .into_iter()
                .any(|(id, body)| id == M_EVT
                    && matches!(SimEvent::decode(&body), Some(SimEvent::System { .. }))),
            "alice gets the block refusal notice"
        );
    }

    /// the aggro target must survive the wire: the monster's bar is red while
    /// it fights a player (m.target != 0) and blue while it wanders idle, so
    /// `m.target` riding encode_ent_upd → Client::apply is the whole feature.
    /// Round-trip it: sim aggro → server encode → client decode.
    #[test]
    fn monster_aggro_target_survives_the_wire() {
        let mut h = Harness::new("aggro_wire");
        let pid = h.world.sim.spawn_player("aggrobot".into(), 0, 1, 0, None);
        let p = h.world.sim.player(pid).unwrap();
        // slime (aggro 5) three tiles away → it aggros the player
        let mid = h.world.sim.spawn_monster(0, "slime", p.x + 3.0, p.y, 0.0);
        for _ in 0..30 {
            h.world.sim.step();
        }
        assert_eq!(
            h.world.sim.monster(mid).unwrap().target, pid,
            "the monster must aggro the player"
        );
        // encode → client decode: the target must ride the wire intact
        let f = h.world.encode_ent_upd();
        // TEMP DEBUG: dump the monster-record region of the payload
        {
            let sim_t = h.world.sim.monster(mid).unwrap().target;
            println!("DEBUG monsters.len={} monsters[0].target={}", h.world.sim.monsters.len(), h.world.sim.monsters[0].target);
            // locate the record by scanning for the key bytes
            let keyb = h.world.sim.monsters[0].key.as_bytes();
            let mut pos = None;
            for i in 0..f.len() {
                if f.len() - i >= 51 && f[i..i + 4] == mid.to_le_bytes() && &f[i + 4..i + 9] == keyb {
                    pos = Some(i);
                    break;
                }
            }
            match pos {
                Some(p) => println!("DEBUG rec@{} target_bytes={:02x?} pid_bytes={:02x?}", p, &f[p + 47..p + 51], &pid.to_le_bytes()),
                None => println!("DEBUG rec not found"),
            }
            let _ = sim_t;
        }
        let mut c = lf_game::client::Client::default();
        c.apply(M_ENT_UPD, &f[4..]);
        println!(
            "decoded monster: target={} id={} zone={} hp={:?} maxhp={:?} size={} humanoid={}",
            c.monsters[0].target, c.monsters[0].id, c.monsters[0].zone,
            c.monsters[0].hp, c.monsters[0].maxhp, c.monsters[0].size, c.monsters[0].humanoid
        );
        println!(
            "decoded player: target={} id={} name={}",
            c.players[0].target, c.players[0].id, c.players[0].name
        );
        assert_eq!(c.monsters[0].target, pid, "the aggro target must survive the wire");
    }
}
