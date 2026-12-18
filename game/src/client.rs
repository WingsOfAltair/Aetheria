//! ============================================================================
//! LUMENFORGE ENGINE — lf-game::client
//! Shared network client core: wire state, events, camera, VFX.
//! Used by BOTH the desktop and web targets (deterministic, std-only).
//! ============================================================================

use std::collections::HashMap;

use lf_core::rgba;
use lf_net::{decode_item, peek_frame, R, W, M_ABILITY, M_AH_BID, M_AH_BUY, M_AH_CANCEL, M_AH_LIST, M_ATTACK, M_BUILD, M_CHAT, M_CRAFT, M_ENT_UPD, M_EVT, M_FULL, M_GM_KICK_BOT, M_GM_SPAWN_BOT, M_GM_TELEPORT, M_HELLO, M_INTERACT, M_ITEM_USE, M_KICK, M_MERCHANT_DELIST, M_MERCHANT_LIST, M_MOVE, M_MOVE_ITEM, M_MOUNT, M_PARTY_INVITE, M_PARTY_INV_RES, M_PARTY_KICK, M_PARTY_LEAVE, M_PARTY_REQ, M_PARTY_RES, M_PARTY_STATE, M_PING, M_QUEST_ABANDON, M_QUEST_ACCEPT, M_SAVE_REQ, M_SHOP_BUY, M_SHOP_SELL, M_ENCHANT, M_EQUIP, M_TRADE_CANCEL, M_TRADE_CONFIRM, M_TRADE_OFFER, M_TRADE_REQ, M_EDIT_CAMP, M_EDIT_NODE, M_EDIT_PORTAL, M_RESET_LEVEL, M_SAVE_LEVEL, M_RUN, M_LOOT, M_LOOT_BAG, M_LOOT_ROLL, M_CREA_REQ, M_CREA_SEL, M_CREA_DEL, M_CREA_DONE, M_CREA_ERR, M_CREA_LIST, M_EDIT_TILE, M_LOGIN, M_REGISTER, M_AUTH_RESULT, M_LOGOUT, M_FRIEND_ADD, M_FRIEND_ADD_NAME, M_FRIEND_DEL, M_BLOCK_ADD, M_BLOCK_DEL, M_SOCIAL_REQ, M_SOCIAL_STATE,
    AUTH_OK, AUTH_TAKEN, AUTH_NO_ACCOUNT, AUTH_BAD_PASSWORD, AUTH_PASSWORD_SHORT,
    AUTH_CONFIRM_MISMATCH, AUTH_BAD_NAME, AUTH_NO_DB};
use lf_rpg::{Item, MOUNTS};

use crate::events::SimEvent;

pub const TILE: i32 = 16;

// ---------------------------------------------------------------------------
// Wire-side item (client copy of lf_rpg::Item)
// ---------------------------------------------------------------------------
#[derive(Clone, Debug, Default)]
pub struct CItem {
    pub key: String,
    pub name: String,
    pub kind: u8,
    pub slot: u8, // 0 weapon 1 armor 2 trinket 255 none
    pub rarity: u32,
    pub count: u32,
    pub atk: f32,
    pub def: f32,
    pub hp: f32,
    pub mp: f32,
    pub enchant: u32,
    pub val: u32,
}
impl CItem {
    pub fn from(it: &Item) -> CItem {
        CItem {
            key: it.key.clone(),
            name: it.name.clone(),
            kind: it.kind as u8,
            slot: it.slot.map(|s| s as u8).unwrap_or(255),
            rarity: it.rarity as u32,
            count: it.count,
            atk: it.atk,
            def: it.def,
            hp: it.hp,
            mp: it.mp,
            enchant: it.enchant,
            val: it.val,
        }
    }
    /// KO-style enchant glow color (white-blue -> gold -> purple -> rainbow base)
    pub fn glow_color(&self) -> u32 {
        match self.enchant {
            1..=3 => rgba(120, 180, 255, 255),
            4..=6 => rgba(120, 255, 160, 255),
            7..=10 => rgba(255, 215, 90, 255),
            11..=15 => rgba(200, 120, 255, 255),
            _ => rgba(255, 120, 255, 255),
        }
    }
}

#[derive(Clone)]
pub struct CPlayer {
    pub id: u32,
    pub name: String,
    pub cls: u32,
    pub zone: u32,
    pub level: u32,
    pub x: f32,
    pub y: f32,
    pub hp: f32,
    pub maxhp: f32,
    pub mp: f32,
    pub maxmp: f32,
    pub gold: u32,
    pub xp: u32,
    pub facing: f32,
    pub dead: bool,
    pub bot: bool,
    pub gm: bool,
    pub combo: bool,
    pub target: u32,
    pub max_ench: u32,
    pub mount: u8, // rideable mount id (0 = on foot, 1.. = MOUNTS)
    pub running: bool, // run toggle: doubles walking speed on foot; a ridden
                       //   mount's gait switch (walk <-> gallop)
    pub anim: u8, // 0 idle, 1 moving, 2 attacking
    /// ability cooldowns (mirrored from the server, ticked locally between
    /// snapshots so the HUD can count down per frame)
    pub ab_cd: [f32; 3],
    /// party id (0 = solo; the anchor player's pid when a party exists)
    pub party: u32,
}

/// One row of the M_PARTY_STATE snapshot: the party/invite/request state of one
/// world player, keyed by target.
#[derive(Clone, Default)]
pub struct CPartyRow {
    pub target: u32,
    pub party: u32,
    pub anchor: u32,
    pub invites: Vec<u32>,
    pub reqs: Vec<u32>,
}

/// One on-screen party notice: an invite aimed at me, or a join request aimed
/// at me as leader — a banner outside the party panel until it expires.
#[derive(Clone)]
pub struct CPartyNotice {
    pub text: String,
    pub t: f32,
}

/// One line of the chat feed. `chan` tags the channel the line belongs to (an
/// lf_net CHAT_* constant); 255 = system/notice lines that show on every tab.
#[derive(Clone)]
pub struct ChatLine {
    pub chan: u8,
    pub col: u32,
    pub text: String,
}

/// One row of the M_SOCIAL_STATE snapshot: a friend of my account. `online`
/// is set while their character is on, and `char_name` carries their name.
#[derive(Clone)]
pub struct CFriend {
    pub account: String,
    pub online: bool,
    pub char_name: String,
}

/// One row of the M_SOCIAL_STATE block list: a blocked account (+ the online
/// character name when they happen to be on).
#[derive(Clone)]
pub struct CBlock {
    pub account: String,
    pub char_name: String,
}

/// An open loot-roll window: the item being rolled on and its local deadline.
#[derive(Clone)]
pub struct OpenRoll {
    pub id: u32,
    pub name: String,
    pub slot: u8,
    pub rarity: u32,
    pub deadline: f32,
    pub x: f32, // the pile's world position (RMB loot-panel check)
    pub y: f32,
}
pub struct CMonster {
    pub id: u32,
    pub key: String,
    pub zone: u32,
    pub x: f32,
    pub y: f32,
    pub hp: f32,
    pub maxhp: f32,
    pub level: u32,
    pub size: f32,
    pub boss: bool,
    pub enraged: bool,
    pub ranged: bool,
    pub humanoid: bool,
    pub target: u32,
}
pub struct CNpc { pub id: u32, pub name: String, pub role: String, pub x: f32, pub y: f32 }
pub struct CNode { pub id: u32, pub x: i32, pub y: i32, pub ty: u8, pub uses: u32 }
pub struct CBuilding { pub x: i32, pub y: i32, pub kind: u8, pub owner: u32, pub hp: f32 }
pub struct CGround { pub zone: u32, pub x: f32, pub y: f32, pub item: CItem }
/// A loot bag: kill pile (kind 0) or world chest (kind 1) — the whole pile of
/// looted items, mirrored from the server's LootBag.
#[derive(Clone)]
pub struct CBag { pub id: u32, pub zone: u32, pub x: f32, pub y: f32, pub kind: u8, pub items: Vec<CItem> }
#[derive(Clone)]
pub struct CQuest { pub key: String, pub status: u8, pub count: u32 }

// ---------------------------------------------------------------------------
// VFX
// ---------------------------------------------------------------------------
pub struct Particle { pub x: f32, pub y: f32, pub vx: f32, pub vy: f32, pub t: f32, pub maxt: f32, pub c: u32, pub size: f32 }
pub struct FloatText { pub x: f32, pub y: f32, pub s: String, pub c: u32, pub t: f32, pub big: bool }

pub struct Fx {
    pub parts: Vec<Particle>,
    pub texts: Vec<FloatText>,
    pub shake: f32,
    pub flash: f32,
    pub flash_c: u32,
}
impl Fx {
    pub fn burst(&mut self, x: f32, y: f32, n: u32, c: u32, speed: f32, life: f32) {
        for i in 0..n {
            let a = (i as f32 / n as f32) * std::f32::consts::PI * 2.0 + (i as f32) * 0.37;
            let v = speed * (0.5 + ((i * 37) % 10) as f32 * 0.06);
            self.parts.push(Particle {
                x, y,
                vx: a.cos() * v,
                vy: a.sin() * v,
                t: 0.0,
                maxt: life * (0.7 + ((i * 13) % 10) as f32 * 0.05),
                c,
                size: 1.0 + ((i % 3) as f32),
            });
        }
    }
    pub fn text(&mut self, x: f32, y: f32, s: &str, c: u32, big: bool) {
        self.texts.push(FloatText { x, y, s: s.to_string(), c, t: 0.0, big });
        if self.texts.len() > 40 {
            self.texts.remove(0);
        }
    }
    pub fn flash(&mut self, c: u32, k: f32) {
        self.flash = k;
        self.flash_c = c;
    }
    pub fn update(&mut self, dt: f32) {
        for p in &mut self.parts {
            p.t += dt;
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.vx *= 1.0 - 3.0 * dt;
            p.vy *= 1.0 - 3.0 * dt;
        }
        self.parts.retain(|p| p.t < p.maxt);
        for t in &mut self.texts {
            t.t += dt;
            t.y -= 14.0 * dt;
        }
        self.texts.retain(|t| t.t < 1.4);
        self.shake = (self.shake - dt * 30.0).max(0.0);
        self.flash = (self.flash - dt * 2.5).max(0.0);
    }
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------
/// Character creation data
#[derive(Clone, Debug)]
pub struct CharDef {
    pub name: String,
    pub cls: u32,
    pub level: u16,
    pub gm: bool,
    pub race: u32,
    pub stats: (u16, u16, u16, u16, u16, u16, u16, u16, u16), // 8 stat slots
}

/// Screen state: login (account gate), title, creation, selection, or world.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scene {
    /// Title screen (logo, new game / load button).
    Title,
    /// Character creation form (name input, class select, stats).
    Creation,
    /// Saved character selection list.
    Selection,
    /// World game loop.
    World,
    /// Account login / registration screen — the boot gate. Sign in (or
    /// register) and the selection screen lists THIS account's characters.
    Login,
}

pub struct Client {
    pub connected: bool,
    pub me: u32,
    pub zone: u32,
    pub map_w: i32,
    pub map_h: i32,
    pub biome: Vec<u8>,
    pub solid: Vec<u8>,
    pub deco: Vec<u8>,
    pub portals: Vec<(i32, i32, u32)>,
    pub nodes: Vec<CNode>,
    pub npcs: Vec<CNpc>,
    pub players: Vec<CPlayer>,
    pub monsters: Vec<CMonster>,
    pub projs: Vec<(f32, f32, bool)>,
    pub ground: Vec<CGround>,
    pub bags: Vec<CBag>,
    pub buildings: Vec<CBuilding>,
    // my character
    pub name: String,
    pub cls: u32,
    /// Character creation (title screen)
    pub char_name: String,
    pub creation_cls: u32,
    pub char_level: u16,
    pub char_gm: bool,
    pub level: u32,
    pub xp: u32,
    pub gold: u32,
    pub tier: u32,
    pub hp: f32,
    pub maxhp: f32,
    pub mp: f32,
    pub maxmp: f32,
    pub inv: Vec<CItem>,
    pub eq: Vec<Option<CItem>>,
    pub chest: Vec<CItem>,
    pub quests: Vec<CQuest>,
    // net buffers
    pub rx: Vec<u8>,
    pub tx: Vec<Vec<u8>>,
    pub kicked: String,
    // view / input (targets write these)
    pub cam_x: f32,
    pub cam_y: f32,
    pub mouse_x: i32,
    pub mouse_y: i32,
    pub lmb: bool,
    pub rmb: bool,
    pub move_dir: (f32, f32),
    pub facing: f32,
    pub lmb_edge: bool,
    pub rmb_edge: bool,
    /// touch widgets: flipped by the renderer once the first touch contact is
    /// seen; stick + action buttons + virtual keyboard only draw from then on
    pub touch_on: bool,
    /// virtual keyboard open (name / chat entry)
    pub kb_open: bool,
    /// virtual keyboard CAPS toggle: letters type upper while on (sticky, so
    /// a mixed-case password doesn't need CAPS between every character)
    pub kb_caps: bool,
    /// virtual keyboard shows the ?123 symbols page instead of letters
    pub kb_sym: bool,
    /// Floating-stick anchor: the stick contact's id + the point the stick
    /// finger first went down. The stick vector is measured from this point,
    /// so a thumb landing anywhere in the zone drags a full-range stick;
    /// cleared when that finger lifts.
    pub stick_anchor: Option<(u32, i32, i32)>,
    /// Smoothed stick vector (-1..1 per axis), eased toward the raw thumb
    /// target every frame so direction changes and releases glide instead of
    /// snapping (touch_state).
    pub stick_vec: (f32, f32),
    /// Smoothed knob offset from the stick zone center; touch_widgets draws
    /// the knob here and it eases back to (0, 0) when the stick is released.
    pub stick_knob: (f32, f32),
    // UI state for creation/selection screens
    pub creation_name_input: String,
    /// inline message on the creation screen (name validation): set by
    /// confirm_creation when the resolved name is blank or over the server's
    /// 25-char name limit; cleared by typing or by a successful send
    pub creation_err: String,
    pub creation_cls_ui: u32,
    pub creation_race: u32,
    pub creation_stats: (u16, u16, u16, u16, u16, u16, u16, u16, u16),
    pub selection_chars: Vec<CharDef>,
    pub selection_page: u32,
    pub selection_chars_per_page: u32,
    pub selection_chars_offset: u32,
    /// Global index of the card picked on the selection screen (set by the
    /// target's select handler; confirm_selection joins THIS character).
    pub selection_sel: u32,
    /// Creation-screen slider being dragged (slot: 0 = level, 2..=8 = the
    /// seven stats). None when no slider is held.
    pub slider_drag: Option<u8>,
    // account state (login screen)
    pub account_name: String,
    pub account_pass: String,
    pub account_confirm: String,
    /// login screen mode: 0 = sign in, 1 = register
    pub login_mode: u8,
    /// focused login field: 0 = username, 1 = password, 2 = confirm
    pub auth_field: u8,
    /// last server message shown under the login form
    pub auth_msg: String,
    /// account authenticated on this session (gates the selection screen)
    pub signed_in: bool,
    /// the signed-in account name (selection screen header)
    pub signed_in_as: String,
    /// credentials of the live account session, committed on auth OK. A kick
    /// or a drop unbinds the account server-side; the fresh socket re-signs
    /// in with these (send_socket_open) so the selection screen lists this
    /// account's characters — not the legacy every-character list.
    pub session_user: String,
    pub session_pass: String,
    // UI state
    pub panel: u8, // 0 none 1 inv 2 quest 3 craft 4 chat 5 gm 6 shop 7 ah 8 editor 9 build 10 loot 11 party 12 social
    pub sel: i32,
    /// in-world options menu (Escape): modal overlay with LOG OUT / EXIT GAME
    pub options_menu: bool,
    /// exit-game request set by the options menu's EXIT GAME button — the
    /// targets check it after draw_frame: desktop leaves the message loop,
    /// the web glue closes the socket + window
    pub quit: bool,
    pub chat_lines: Vec<ChatLine>,
    pub chat_buf: String,
    /// friends-panel text entry: the character name typed to add a friend
    /// (sent as M_FRIEND_ADD_NAME)
    pub social_buf: String,
    /// outgoing chat channel (an lf_net CHAT_* constant): what the chat panel's
    /// tabs select and what SEND / ENTER sends on
    pub chat_chan: u8,
    /// private-message target: a character name (online) or account (offline)
    pub chat_target: String,
    /// friends list (M_SOCIAL_STATE)
    pub friends: Vec<CFriend>,
    /// block list (M_SOCIAL_STATE)
    pub blocks: Vec<CBlock>,
    /// social panel view: 0 = friends, 1 = blocks
    pub social_view: u8,
    pub fx: Fx,
    pub boss_active: bool,
    pub boss_countdown: f32,
    pub t: f32,
    pub last_move_sent: (i8, i8),
    pub ping_t: f32,
    pub ping_sent: f32,
    pub ping_ms: f32,
    /// party snapshot rows (M_PARTY_STATE): target, party, anchor, invites, reqs
    pub party: Vec<CPartyRow>,
    /// on-screen party notices (invite / join-request banners), newest last
    pub party_notices: Vec<CPartyNotice>,
    /// open loot-roll windows (LootOpen events), pruned when resolved or expired
    pub open_rolls: Vec<OpenRoll>,
    /// Current scene screen.
    pub scene: Scene,
}

impl Default for Client {
    fn default() -> Self {
        Client {
            connected: false,
            me: 0,
            zone: 0,
            map_w: 0,
            map_h: 0,
            biome: Vec::new(),
            solid: Vec::new(),
            deco: Vec::new(),
            portals: Vec::new(),
            nodes: Vec::new(),
            npcs: Vec::new(),
            players: Vec::new(),
            monsters: Vec::new(),
            projs: Vec::new(),
            ground: Vec::new(),
            bags: Vec::new(),
            buildings: Vec::new(),
            name: String::new(),
            cls: 0,
            char_name: "adventurer".to_string(),
            creation_cls: 0,
            creation_cls_ui: 0,
            char_level: 1,
            char_gm: false,
            level: 1,
            xp: 0,
            gold: 0,
            tier: 0,
            hp: 1.0,
            maxhp: 1.0,
            mp: 1.0,
            maxmp: 1.0,
            inv: Vec::new(),
            eq: vec![None, None, None],
            chest: Vec::new(),
            quests: Vec::new(),
            rx: Vec::new(),
            tx: Vec::new(),
            kicked: String::new(),
            cam_x: 0.0,
            cam_y: 0.0,
            mouse_x: 0,
            mouse_y: 0,
            lmb: false,
            rmb: false,
            move_dir: (0.0, 0.0),
            facing: 0.0,
            lmb_edge: false,
            rmb_edge: false,
            touch_on: false,
            kb_open: false,
            kb_caps: false,
            kb_sym: false,
            stick_anchor: None,
            stick_vec: (0.0, 0.0),
            stick_knob: (0.0, 0.0),
            panel: 0,
            sel: -1,
            options_menu: false,
            quit: false,
            chat_lines: Vec::new(),
            chat_buf: String::new(),
            social_buf: String::new(),
            chat_chan: 0,
            chat_target: String::new(),
            friends: Vec::new(),
            blocks: Vec::new(),
            social_view: 0,
            fx: Fx { parts: Vec::new(), texts: Vec::new(), shake: 0.0, flash: 0.0, flash_c: 0 },
            boss_active: false,
            boss_countdown: 0.0,
            t: 0.0,
            last_move_sent: (0, 0),
            ping_t: 0.0,
            ping_sent: 0.0,
            ping_ms: 0.0,
            party: Vec::new(),
            party_notices: Vec::new(),
            open_rolls: Vec::new(),
            scene: Scene::Login,
            account_name: String::new(),
            account_pass: String::new(),
            account_confirm: String::new(),
            login_mode: 0,
            auth_field: 0,
            auth_msg: String::new(),
            signed_in: false,
            signed_in_as: String::new(),
            session_user: String::new(),
            session_pass: String::new(),
            creation_err: String::new(),
            creation_name_input: String::new(),
            creation_race: 0,
            creation_stats: (50, 50, 50, 50, 50, 50, 50, 50, 50),
            selection_chars: Vec::new(),
            selection_page: 0,
            selection_chars_per_page: 8,
            selection_chars_offset: 0,
            selection_sel: 0,
            slider_drag: None,
        }
    }
}

impl Client {
    pub fn new() -> Self {
        Client {
            connected: false,
            me: 0,
            zone: 0,
            map_w: 0,
            map_h: 0,
            biome: Vec::new(),
            solid: Vec::new(),
            deco: Vec::new(),
            portals: Vec::new(),
            nodes: Vec::new(),
            npcs: Vec::new(),
            players: Vec::new(),
            monsters: Vec::new(),
            projs: Vec::new(),
            ground: Vec::new(),
            bags: Vec::new(),
            buildings: Vec::new(),
            name: String::new(),
            cls: 0,
            char_name: "adventurer".to_string(),
            creation_cls: 0,
            creation_cls_ui: 0,
            char_level: 1,
            char_gm: false,
            level: 1,
            xp: 0,
            gold: 0,
            tier: 0,
            hp: 1.0,
            maxhp: 1.0,
            mp: 1.0,
            maxmp: 1.0,
            inv: Vec::new(),
            eq: vec![None, None, None],
            chest: Vec::new(),
            quests: Vec::new(),
            rx: Vec::new(),
            tx: Vec::new(),
            kicked: String::new(),
            cam_x: 0.0,
            cam_y: 0.0,
            mouse_x: 0,
            mouse_y: 0,
            lmb: false,
            rmb: false,
            move_dir: (0.0, 0.0),
            facing: 0.0,
            lmb_edge: false,
            rmb_edge: false,
            touch_on: false,
            kb_open: false,
            kb_caps: false,
            kb_sym: false,
            stick_anchor: None,
            stick_vec: (0.0, 0.0),
            stick_knob: (0.0, 0.0),
            panel: 0,
            sel: -1,
            options_menu: false,
            quit: false,
            chat_lines: Vec::new(),
            chat_buf: String::new(),
            social_buf: String::new(),
            chat_chan: 0,
            chat_target: String::new(),
            friends: Vec::new(),
            blocks: Vec::new(),
            social_view: 0,
            fx: Fx { parts: Vec::new(), texts: Vec::new(), shake: 0.0, flash: 0.0, flash_c: 0 },
            boss_active: false,
            boss_countdown: 0.0,
            t: 0.0,
            last_move_sent: (0, 0),
            ping_t: 0.0,
            ping_sent: 0.0,
            ping_ms: 0.0,
            party: Vec::new(),
            party_notices: Vec::new(),
            open_rolls: Vec::new(),
            scene: Scene::Login,
            account_name: String::new(),
            account_pass: String::new(),
            account_confirm: String::new(),
            login_mode: 0,
            auth_field: 0,
            auth_msg: String::new(),
            signed_in: false,
            signed_in_as: String::new(),
            session_user: String::new(),
            session_pass: String::new(),
            creation_err: String::new(),
            creation_name_input: String::new(),
            creation_race: 0,
            creation_stats: (50, 50, 50, 50, 50, 50, 50, 50, 50),
            selection_chars: Vec::new(),
            selection_page: 0,
            selection_chars_per_page: 8,
            selection_chars_offset: 0,
            selection_sel: 0,
            slider_drag: None,
        }
    }

    // ----- sending ---------------------------------------------------------
    fn send_raw(&mut self, id: u16, payload: &[u8]) {
        let mut f = Vec::with_capacity(payload.len() + 4);
        f.extend_from_slice(&id.to_le_bytes());
        f.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        f.extend_from_slice(payload);
        self.tx.push(f);
    }

    pub fn send_hello(&mut self, name: &str, cls: u32, level: u32, gm: bool) {
        let mut w = W::new();
        w.strf(name, 32);
        w.u8(cls.min(2) as u8);
        w.u16(level as u16);
        w.u8(if gm { 1 } else { 0 });
        self.send_raw(M_HELLO, &w.b);
    }

    /// Send a character creation request to the server.
    pub fn send_create_char(&mut self) {
        let mut w = W::new();
        w.u8(0); // sub_id = 0 (full)
        // name (strf 32) — the creation form / selection card types into
        // creation_name_input and takes priority; the title screen's quick
        // name (char_name) is the fallback, then the default join name.
        let name = if !self.creation_name_input.is_empty() {
            self.creation_name_input.clone()
        } else if !self.char_name.is_empty() {
            self.char_name.clone()
        } else {
            "adventurer".to_string()
        };
        w.strf(&name, 32);
        // class (u8)
        w.u8(self.creation_cls_ui as u8);
        // race (u8)
        w.u8(self.creation_race as u8);
        // level (u16)
        w.u16(self.creation_stats.0);
        // GM flag (u8)
        w.u8(if self.creation_stats.1 != 0 { 1 } else { 0 });
        // stats (9 u16s)
        let (s0, s1, s2, s3, s4, s5, s6, s7, s8) = self.creation_stats;
        w.u16(s0);
        w.u16(s1);
        w.u16(s2);
        w.u16(s3);
        w.u16(s4);
        w.u16(s5);
        w.u16(s6);
        w.u16(s7);
        w.u16(s8);
        self.send_raw(M_CREA_REQ, &w.b);
    }

    /// Send a character selection request (with offset/limit) to the server.
    pub fn send_select_chars(&mut self) {
        let mut w = W::new();
        w.u8(0); // sub_id = 0 (full)
        // offset (u32)
        w.u32(self.selection_chars_offset as u32);
        // limit (u32)
        w.u32(self.selection_chars_per_page as u32);
        self.send_raw(M_CREA_SEL, &w.b);
    }

    /// Socket opened (boot or reconnect) — the target's per-scene first send.
    /// Off the login gate with a live account session, re-sign in first: a
    /// kick or a drop unbound the account server-side, and without the re-bind
    /// the selection screen would list every character on the server (the
    /// legacy every-character list) instead of this account's own. The
    /// M_AUTH_RESULT pulls the owner-filtered list (apply_auth_result sends
    /// the post-auth request).
    pub fn send_socket_open(&mut self) {
        if self.scene != Scene::Login && !self.session_user.is_empty() {
            let mut w = W::new();
            w.u8(0);
            w.strf(&self.session_user, 24);
            w.strf(&self.session_pass, 32);
            self.send_raw(M_LOGIN, &w.b);
            return;
        }
        self.send_select_chars();
    }

    /// Send a delete request for a saved character (selection screen's
    /// Delete button). The server drops it from all five tables and replies
    /// M_CREA_LIST, so the card list refreshes without a second request.
    pub fn send_delete_char(&mut self, name: &str) {
        let mut w = W::new();
        w.u8(0); // sub_id = 0 (full)
        w.strf(name, 32);
        self.send_raw(M_CREA_DEL, &w.b);
    }

    /// Delete the picked saved character (selection screen). No-op while
    /// nothing is selected (selection_sel stays 0xFFFFFFFF until a card is
    /// clicked).
    pub fn delete_selected_char(&mut self) {
        let idx = self.selection_sel as usize;
        if idx < self.selection_chars.len() {
            let name = self.selection_chars[idx].name.clone();
            self.send_delete_char(&name);
        }
    }

    pub fn go_to_creation(&mut self) {
        self.scene = Scene::Creation;
        self.creation_name_input.clear();
        self.creation_err.clear();
        self.creation_cls = 0;
        self.creation_cls_ui = 0;
        self.creation_race = 0;
        // (level, gm, str, dex, con, int, agi, vit, lck) -- level 1, no GM,
        // stats 50: matches the creation screen's default values.
        self.creation_stats = (1, 0, 50, 50, 50, 50, 50, 50, 50);
    }

    /// Go to the character selection screen.
    pub fn go_to_selection(&mut self) {
        self.scene = Scene::Selection;
        self.selection_chars_offset = 0;
        self.selection_page = 0;
        self.selection_chars_per_page = 8;
    }

    /// Go to the world (join the game).
    pub fn go_to_world(&mut self) {
        self.scene = Scene::World;
    }

    /// Go to the title screen.
    pub fn go_to_title(&mut self) {
        self.scene = Scene::Title;
        self.creation_name_input.clear();
        self.creation_cls = 0;
        self.creation_race = 0;
        self.creation_stats.0 = 1;
        self.creation_stats = (50, 50, 50, 50, 50, 50, 50, 50, 1);
        self.creation_stats = (50, 50, 50, 50, 50, 50, 50, 50, 50);
        self.selection_chars.clear();
        self.selection_page = 0;
        self.selection_chars_offset = 0;
    }

    /// Go to the login screen (the account gate): clear the form and the
    /// session's signed-in state.
    pub fn go_to_login(&mut self) {
        self.scene = Scene::Login;
        self.account_name.clear();
        self.account_pass.clear();
        self.account_confirm.clear();
        self.login_mode = 0;
        self.auth_field = 0;
        self.auth_msg.clear();
        self.signed_in = false;
        self.signed_in_as.clear();
        self.selection_chars.clear();
        self.selection_page = 0;
        self.selection_chars_offset = 0;
    }

    /// LOG OUT on the selection screen: tell the server to drop the socket's
    /// account and return to the login screen. The stored session credentials
    /// go too — the login gate re-authenticates from here.
    pub fn log_out(&mut self) {
        self.send_raw(M_LOGOUT, &[]);
        self.session_user.clear();
        self.session_pass.clear();
        self.go_to_login();
    }

    /// LOG OUT in the world (options menu): leave the world back to the
    /// character selection screen. M_LOGOUT sub 1 tells the server to save +
    /// drop this character's entity while KEEPING the account binding (the
    /// selection screen's account log-out sends the empty payload instead);
    /// the server replies the refreshed M_CREA_LIST, which flips the scene.
    pub fn logout_to_selection(&mut self) {
        self.options_menu = false;
        self.send_raw(M_LOGOUT, &[1]);
        self.go_to_selection();
    }

    /// Send the sign-in request (M_LOGIN).
    pub fn send_login(&mut self) {
        let mut w = W::new();
        w.u8(0);
        w.strf(&self.account_name, 24);
        w.strf(&self.account_pass, 32);
        self.send_raw(M_LOGIN, &w.b);
    }

    /// Send the sign-up request (M_REGISTER, with the confirm field).
    pub fn send_register(&mut self) {
        let mut w = W::new();
        w.u8(0);
        w.strf(&self.account_name, 24);
        w.strf(&self.account_pass, 32);
        w.strf(&self.account_confirm, 32);
        self.send_raw(M_REGISTER, &w.b);
    }

    /// ENTER / submit button: sign in or register depending on the mode tab.
    pub fn submit_login(&mut self) {
        if self.login_mode == 1 {
            self.send_register();
        } else {
            self.send_login();
        }
    }

    /// Confirm character creation (send to server). The name is validated
    /// inline first: the server kicks the socket on a bad name ("bad name") —
    /// a fatal-looking disconnect for what is a form error. A blank name, one
    /// over the server's 25-char limit, or one this account already owns shows
    /// the message next to the name input instead of dropping the connection.
    /// A name ANOTHER account owns never reaches this check — the client only
    /// knows its own roster — the server answers M_CREA_ERR for that.
    pub fn confirm_creation(&mut self) {
        let name = self.creation_name_input.trim().to_string();
        if name.is_empty() {
            self.creation_err = "name: required".into();
            return;
        }
        if name.len() > 25 {
            self.creation_err = "pick a shorter name (25 chars max)".into();
            return;
        }
        if self
            .selection_chars
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(&name))
        {
            self.creation_err = "name: already taken".into();
            return;
        }
        self.creation_err.clear();
        self.send_create_char();
    }

    /// Cancel creation and go back to the selection screen (the hub).
    pub fn cancel_creation(&mut self) {
        self.go_to_selection();
    }

    /// Confirm character selection: enter the world with the picked card.
    /// Fills the creation fields with the character's values (what
    /// send_create_char packs) and sends the join request; the server loads
    /// the saved character by name and M_CREA_DONE flips scene to World.
    pub fn confirm_selection(&mut self) {
        if self.selection_chars.is_empty() {
            return;
        }
        // The picked card (selection_sel), not the page cursor: a_selection_*
        // set it when a card was clicked, and it stays 0xFFFFFFFF until then.
        let idx = self.selection_sel as usize;
        if idx >= self.selection_chars.len() {
            return; // nothing picked yet
        }
        let c = self.selection_chars[idx].clone();
        self.creation_name_input = c.name;
        self.creation_cls = c.cls;
        self.creation_cls_ui = c.cls;
        self.creation_race = c.race;
        // The list frame carries level/GM in dedicated fields and zeroes
        // the stat block, so fold level/GM into slots 0/1 (what
        // send_create_char packs) and keep the stat slots.
        self.creation_stats = (
            c.level as u16, c.gm as u16,
            c.stats.2, c.stats.3, c.stats.4, c.stats.5,
            c.stats.6, c.stats.7, c.stats.8,
        );
        self.send_create_char();
    }

    /// Apply a full frame that carries character creation/selection data.
    pub fn apply_creation_full(&mut self, p: &[u8]) {
        let mut r = R::new(p);
        match r.u8() {
            0 => {
                // Full character record from server (creation complete or selection response).
                // Fields: sub_id, pid, name (strf 32), cls, race, level, gm, xp, gold,
                //          hp, maxhp, mp, maxmp, atk, def, spd, crit, dodge, heal, mana,
                //          enchant, val, inventory items, equipment slots, quests, etc.
                // For the selection screen, we just need name, cls, race, level, gm, stats.
                let _pid = r.u32();
                let name = r.strf(32);
                let cls = r.u8() as u32;
                let race = r.u8() as u32;
                let level = r.u8() as u32;
                let gm = r.u8();
                let xp = r.u32();
                let gold = r.u32();
                let hp = r.f32();
                let maxhp = r.f32();
                let mp = r.f32();
                let maxmp = r.f32();
                let atk = r.f32();
                let def = r.f32();
                let spd = r.f32();
                let crit = r.f32();
                let dodge = r.f32();
                let heal = r.f32();
                let mana = r.f32();
                let ench = r.u16();
                let val = r.u32();
                // For selection screen, store the character data.
                // We'll parse the remaining fields as stats if this is a creation response.
                // For now, we assume the server sends stats after the item fields.
                let _inv_n = r.u32() as usize;
                // Skip inventory, equipment, quests, etc.
                // For simplicity, we'll just store what we have and assume stats follow.
                // In practice, the server will send a separate response for selection.
                // For now, we'll just store the basic info and assume stats are embedded.
                // This is a simplification — the real server will send stats separately.
                self.selection_chars.push(CharDef {
                    name: name.clone(),
                    cls,
                    race,
                    level: level as u16,
                    gm: gm != 0,
                    stats: (0, 0, 0, 0, 0, 0, 0, 0, 0),
                });
                self.chat_lines.push(ChatLine { chan: 255, col: 0xFFFF, text: format!("Character created: {} (level {})", name, level) });
            }
            1 => {
                // Selection list response.
                // Fields: sub_id, count, then for each: pid, name (strf 32), cls, race, level, gm, xp, gold.
                let count = r.u32() as usize;
                self.selection_chars.clear();
                for _ in 0..count {
                    let _pid = r.u32();
                    let name = r.strf(32);
                    let cls = r.u8() as u32;
                    let race = r.u8() as u32;
                    let level = r.u8() as u32;
                    let gm = r.u8();
                    let xp = r.u32();
                    let gold = r.u32();
                    self.selection_chars.push(CharDef {
                        name: name.clone(),
                        cls,
                        race,
                        level: level as u16,
                        gm: gm != 0,
                        stats: (0, 0, 0, 0, 0, 0, 0, 0, 0),
                    });
                }
                self.selection_page = 0;
                self.selection_chars_offset = 0;
                // the list was rebuilt — no card is picked until one is clicked
                self.selection_sel = 0xFFFFFFFF;
            }
            _ => {}
        }
    }
    pub fn send_ping(&mut self) {
        self.ping_sent = self.t;
        self.send_raw(M_PING, b"pt");
    }
    pub fn send_move(&mut self, dx: i8, dy: i8) {
        if (dx, dy) == self.last_move_sent {
            return;
        }
        self.last_move_sent = (dx, dy);
        let mut w = W::new();
        w.i8(dx);
        w.i8(dy);
        self.send_raw(M_MOVE, &w.b);
    }
    pub fn send_attack(&mut self, target: u32) {
        let mut w = W::new();
        w.u32(target);
        self.send_raw(M_ATTACK, &w.b);
    }
    pub fn send_ability(&mut self, i: u8) {
        let mut w = W::new();
        w.u8(i);
        self.send_raw(M_ABILITY, &w.b);
    }
    pub fn send_item_use(&mut self, i: u8) {
        let mut w = W::new();
        w.u8(i);
        self.send_raw(M_ITEM_USE, &w.b);
    }
    pub fn send_interact(&mut self, id: u32) {
        let mut w = W::new();
        w.u32(id);
        self.send_raw(M_INTERACT, &w.b);
    }
    pub fn send_craft(&mut self, i: u32) {
        let mut w = W::new();
        w.u32(i);
        self.send_raw(M_CRAFT, &w.b);
    }
    pub fn send_enchant(&mut self, slot: u8) {
        let mut w = W::new();
        w.u8(slot);
        self.send_raw(M_ENCHANT, &w.b);
    }
    pub fn send_shop_buy(&mut self, i: u32) {
        let mut w = W::new();
        w.u32(i);
        self.send_raw(M_SHOP_BUY, &w.b);
    }
    pub fn send_shop_sell(&mut self, i: u8) {
        let mut w = W::new();
        w.u8(i);
        self.send_raw(M_SHOP_SELL, &w.b);
    }
    pub fn send_equip(&mut self, i: u8) {
        let mut w = W::new();
        w.u8(i);
        self.send_raw(M_EQUIP, &w.b);
    }
    pub fn send_build(&mut self, kind: u8, x: i32, y: i32) {
        let mut w = W::new();
        w.u8(kind);
        w.i32(x);
        w.i32(y);
        self.send_raw(M_BUILD, &w.b);
    }
    pub fn send_move_item(&mut self, a: u8, b: u8) {
        let mut w = W::new();
        w.u8(a);
        w.u8(b);
        self.send_raw(M_MOVE_ITEM, &w.b);
    }

    /// ride / dismount: desired mount id (0 = on foot, 1.. = MOUNTS table)
    pub fn send_mount(&mut self, id: u8) {
        let mut w = W::new();
        w.u8(id);
        self.send_raw(M_MOUNT, &w.b);
    }

    /// run toggle (0 = walking, 1 = running; while ridden it switches the
    /// mount's gait instead of stacking speed)
    pub fn send_run(&mut self, on: u8) {
        let mut w = W::new();
        w.u8(on);
        self.send_raw(M_RUN, &w.b);
    }

    /// LOOT: collect the ground drops around the player (dead-monster loot,
    /// dropped items) — the LOOT touch button + L hotkey. The sim sweeps a
    /// generous radius; the walk-over pickup only covers the tiny tier radius.
    pub fn send_loot(&mut self) {
        self.send_raw(M_LOOT, &[]);
    }

    /// Loot panel TAKE: collect one treasure bag's whole pile (bag id). The
    /// server range-checks against the bag position and leaves refused items
    /// in the bag when the inventory is full.
    pub fn send_loot_bag(&mut self, bag_id: u32) {
        let mut w = W::new();
        w.u32(bag_id);
        self.send_raw(M_LOOT_BAG, &w.b);
    }

    /// Party: ask a player for an invite (target pid).
    pub fn send_party_req(&mut self, target: u32) {
        let mut w = W::new();
        w.u32(target);
        self.send_raw(M_PARTY_REQ, &w.b);
    }

    /// Party: offer a player a spot (target pid) — the invite lands on the
    /// inviter's anchor list; the invitee answers with send_party_inv_res.
    pub fn send_party_invite(&mut self, target: u32) {
        let mut w = W::new();
        w.u32(target);
        self.send_raw(M_PARTY_INVITE, &w.b);
    }

    /// Party: the leader drops a member from the party (target pid).
    pub fn send_party_kick(&mut self, target: u32) {
        let mut w = W::new();
        w.u32(target);
        self.send_raw(M_PARTY_KICK, &w.b);
    }

    /// Party: leave the current party.
    pub fn send_party_leave(&mut self) {
        self.send_raw(M_PARTY_LEAVE, &[]);
    }

    /// Party: the anchor answers a join request (who, ok).
    pub fn send_party_res(&mut self, who: u32, ok: bool) {
        let mut w = W::new();
        w.u32(who);
        w.u8(ok as u8);
        self.send_raw(M_PARTY_RES, &w.b);
    }

    /// Party: the invitee answers an invite (inviter, ok).
    pub fn send_party_inv_res(&mut self, inviter: u32, ok: bool) {
        let mut w = W::new();
        w.u32(inviter);
        w.u8(ok as u8);
        self.send_raw(M_PARTY_INV_RES, &w.b);
    }

    /// Loot roll: roll on an open window (roll id, rule 0 NEED 1 GREED 2 OFFSPEC 3 PASS).
    pub fn send_loot_roll(&mut self, roll_id: u32, rule: u8) {
        let mut w = W::new();
        w.u32(roll_id);
        w.u8(rule);
        self.send_raw(M_LOOT_ROLL, &w.b);
    }

    /// RIDE cycle (touch button + M hotkey): on foot -> each mount in turn ->
    /// dismount. The server is the authority; the client only picks the next
    /// state from its own mirror and asks for it (M_MOUNT carries the id).
    pub fn toggle_mount(&mut self) {
        if self.me == 0 {
            return;
        }
        let cur = self.my().map(|p| p.mount).unwrap_or(0);
        // cycle list: 0 (on foot) followed by every mount id, in table order
        let ids: Vec<u8> = std::iter::once(0u8).chain(MOUNTS.iter().map(|m| m.id)).collect();
        let idx = ids.iter().position(|m| *m == cur).unwrap_or(0);
        self.send_mount(ids[(idx + 1) % ids.len()]);
    }

    /// RUN toggle (touch button + Shift hotkey): doubles walking speed on foot;
    /// while ridden it switches the mount's gait (walk <-> gallop)
    pub fn toggle_run(&mut self) {
        if self.me == 0 {
            return;
        }
        let cur = self.my().map(|p| p.running).unwrap_or(false);
        self.send_run(if cur { 0 } else { 1 });
    }
    /// Chat: send one line on a channel. `target` only matters for
    /// CHAT_PRIVATE (the receiver's character name or account name — the
    /// server routes it live or stores it as a PM when they're offline).
    pub fn send_chat_msg(&mut self, chan: u8, target: &str, s: &str) {
        let mut w = W::new();
        w.u8(chan.min(lf_net::CHAT_PRIVATE));
        if chan == lf_net::CHAT_PRIVATE {
            w.strf(target, 24);
        }
        w.bytes(s.as_bytes());
        self.send_raw(M_CHAT, &w.b);
    }

    /// Social: add a player to the friend list (target pid).
    pub fn send_friend_add(&mut self, target: u32) {
        let mut w = W::new();
        w.u32(target);
        self.send_raw(M_FRIEND_ADD, &w.b);
    }

    /// Social: add a friend by character name — the server resolves the
    /// character's owning account, so it works online or offline and at any
    /// distance.
    pub fn send_friend_add_name(&mut self, name: &str) {
        let mut w = W::new();
        w.strf(name, 32);
        self.send_raw(M_FRIEND_ADD_NAME, &w.b);
    }

    /// Social: remove one friend (their account name).
    pub fn send_friend_del(&mut self, account: &str) {
        let mut w = W::new();
        w.strf(account, 24);
        self.send_raw(M_FRIEND_DEL, &w.b);
    }

    /// Social: block a player's account (target pid) — blocks their chat,
    /// party invites and private messages in both directions.
    pub fn send_block_add(&mut self, target: u32) {
        let mut w = W::new();
        w.u32(target);
        self.send_raw(M_BLOCK_ADD, &w.b);
    }

    /// Social: unblock an account.
    pub fn send_block_del(&mut self, account: &str) {
        let mut w = W::new();
        w.strf(account, 24);
        self.send_raw(M_BLOCK_DEL, &w.b);
    }

    /// Social: re-request the friends/blocks snapshot (after a drop, say).
    pub fn send_social_req(&mut self) {
        self.send_raw(M_SOCIAL_REQ, &[]);
    }
    pub fn send_quest_accept(&mut self, key: &str) {
        let mut w = W::new();
        w.strf(key, 24);
        self.send_raw(M_QUEST_ACCEPT, &w.b);
    }
    pub fn send_quest_abandon(&mut self, key: &str) {
        let mut w = W::new();
        w.strf(key, 24);
        self.send_raw(M_QUEST_ABANDON, &w.b);
    }
    pub fn send_connect(&mut self) {
        // If we're on the title screen, send a creation request instead of a plain HELLO.
        // If we're in the world, send a normal HELLO.
        match self.scene {
            Scene::Login => {
                // Boot gate: the login screen owns the first send — the user
                // types credentials and hits ENTER (or clicks SIGN IN /
                // REGISTER). Nothing to send on socket open.
            }
            Scene::Title => {
                // Send a creation request. The server will respond with M_FULL frames.
                self.send_create_char();
            }
            Scene::Creation => {
                self.send_create_char();
            }
            Scene::Selection => {
                self.send_select_chars();
            }
            Scene::World => {
                // Normal join: drop stale HELLOs and send a standard HELLO.
                self.tx.retain(|f| f.len() < 4 || u16::from_le_bytes([f[0], f[1]]) != M_HELLO);
                let name = if self.char_name.is_empty() {
                    "adventurer".to_string()
                } else {
                    self.char_name.clone()
                };
                self.send_hello(&name, self.creation_cls, self.creation_stats.0 as u32, self.creation_stats.1 != 0);
            }
        }
    }

    pub fn send_save_req(&mut self) {
        self.send_raw(M_SAVE_REQ, b"");
    }
    pub fn send_gm_spawn_bot(&mut self, mode: u8, name: &str, cls: u8, style: u8, level: u16) {
        let mut w = W::new();
        w.u8(mode);
        w.strf(name, 20);
        w.u8(cls);
        w.u8(style);
        w.u16(level);
        self.send_raw(M_GM_SPAWN_BOT, &w.b);
    }
    pub fn send_gm_kick(&mut self, id: u32) {
        let mut w = W::new();
        w.u32(id);
        self.send_raw(M_GM_KICK_BOT, &w.b);
    }
    pub fn send_gm_teleport(&mut self, x: i32, y: i32) {
        let mut w = W::new();
        w.i32(x);
        w.i32(y);
        self.send_raw(M_GM_TELEPORT, &w.b);
    }
    // level editor
    pub fn send_edit_tile(&mut self, zone: u32, x: i32, y: i32, biome: u8, solid: u8, deco: u8) {
        let mut w = W::new();
        w.u32(zone); w.i32(x); w.i32(y); w.u8(biome); w.u8(solid); w.u8(deco);
        self.send_raw(M_EDIT_TILE, &w.b);
    }
    pub fn send_edit_node(&mut self, zone: u32, x: i32, y: i32, ty: u8) {
        let mut w = W::new();
        w.u32(zone); w.i32(x); w.i32(y); w.u8(ty);
        self.send_raw(M_EDIT_NODE, &w.b);
    }
    pub fn send_edit_camp(&mut self, zone: u32, x: i32, y: i32) {
        let mut w = W::new();
        w.u32(zone); w.i32(x); w.i32(y);
        self.send_raw(M_EDIT_CAMP, &w.b);
    }
    pub fn send_edit_portal(&mut self, zone: u32, x: i32, y: i32, target: u32) {
        let mut w = W::new();
        w.u32(zone); w.i32(x); w.i32(y); w.u32(target);
        self.send_raw(M_EDIT_PORTAL, &w.b);
    }
    pub fn send_save_level(&mut self, zone: u32) {
        let mut w = W::new();
        w.u32(zone);
        self.send_raw(M_SAVE_LEVEL, &w.b);
    }
    pub fn send_reset_level(&mut self, zone: u32) {
        let mut w = W::new();
        w.u32(zone);
        self.send_raw(M_RESET_LEVEL, &w.b);
    }

    // ----- receiving ---------------------------------------------------------
    /// Feed raw WebSocket payload bytes.
    pub fn feed(&mut self, data: &[u8]) {
        self.rx.extend_from_slice(data);
        let mut off = 0;
        while let Some((id, len)) = peek_frame(&self.rx[off..]) {
            // copy the frame out before borrowing self mutably
            let frame = self.rx[off..off + 4 + len].to_vec();
            off += 4 + len;
            self.apply(id, &frame[4..]);
        }
        if off > 0 {
            self.rx.drain(..off);
        }
    }

    pub fn apply(&mut self, id: u16, p: &[u8]) {
        match id {
            M_FULL => self.apply_full(p),
            M_ENT_UPD => self.apply_ent_upd(p),
            M_EVT => {
                if let Some(ev) = SimEvent::decode(p) {
                    self.apply_event(&ev);
                }
            }
            M_KICK => {
                let mut r = R::new(p);
                self.kicked = r.strf(64);
                self.connected = false;
                // the kick screen covers everything — clear a stale options
                // menu so re-entering the world doesn't inherit it
                self.options_menu = false;
                // The kick ended the session: drop the auth state so the
                // reconnecting client lands on the login gate (see the
                // M_CREA_LIST scene gate). The stored session credentials
                // survive — send_socket_open re-binds the account on the
                // fresh socket, so the selection screen comes back
                // owner-filtered instead of listing everyone's characters.
                self.scene = Scene::Login;
                self.signed_in = false;
                self.signed_in_as.clear();
            }
            M_PING => {
                if self.ping_sent > 0.0 {
                    self.ping_ms = (self.t - self.ping_sent) * 1000.0;
                }
            }
            M_CREA_DONE => {
                // Character creation complete — transition to world.
                self.scene = Scene::World;
            }
            M_CREA_ERR => {
                // Creation request rejected server-side: the name belongs to
                // another account. Show the reason on the creation screen —
                // the shared join core used to kick the socket for this, which
                // read as a fatal disconnect for what is a form error.
                let mut r = R::new(p);
                let reason = r.strf(64);
                self.creation_err = if reason.is_empty() {
                    "creation: rejected".into()
                } else {
                    reason
                };
            }
            M_AUTH_RESULT=> {
                // Account gate verdict: ok flips signed_in and pulls this
                // account's character list; a failure shows the message under
                // the form and jumps to the field the error is about.
                self.apply_auth_result(p);
            }
            M_CREA_LIST => {
                // Character selection list — parse and store. Gate: the
                // socket-open list request (send_socket_open) can land while
                // the client still sits on the login screen, so an
                // unauthenticated list is stored but does NOT flip the scene;
                // the post-auth list (signed_in) does, along with delete
                // refreshes on the selection screen.
                self.apply_creation_full(p);
                if self.scene != Scene::Login || self.signed_in {
                    self.scene = Scene::Selection;
                }
            }
            M_PARTY_STATE => self.apply_party_state(p),
            M_SOCIAL_STATE => self.apply_social_state(p),
            _ => {}
        }
    }

    fn apply_social_state(&mut self, p: &[u8]) {
        let mut r = R::new(p);
        let nf = r.u16() as usize;
        self.friends.clear();
        for _ in 0..nf {
            let account = r.strf(24);
            let online = r.u8() != 0;
            let char_name = r.strf(32);
            self.friends.push(CFriend { account, online, char_name });
        }
        let nb = r.u16() as usize;
        self.blocks.clear();
        for _ in 0..nb {
            let account = r.strf(24);
            let char_name = r.strf(32);
            self.blocks.push(CBlock { account, char_name });
        }
    }

    fn apply_party_state(&mut self, p: &[u8]) {
        let mut r = R::new(p);
        let n = r.u16() as usize;
        // notices: invites aimed at me and join requests aimed at me as leader,
        // diffed against the previous snapshot so only new ones announce (the
        // first snapshot after a world entry announces whatever is pending)
        let old: Vec<(u32, Vec<u32>, Vec<u32>)> = self
            .party
            .iter()
            .map(|o| (o.target, o.invites.clone(), o.reqs.clone()))
            .collect();
        self.party.clear();
        for _ in 0..n {
            let target = r.u32();
            let party = r.u32();
            let anchor = r.u32();
            let ninv = r.u32() as usize;
            let mut invites = Vec::with_capacity(ninv.min(64));
            for _ in 0..ninv {
                invites.push(r.u32());
            }
            let nreq = r.u32() as usize;
            let mut reqs = Vec::with_capacity(nreq.min(64));
            for _ in 0..nreq {
                reqs.push(r.u32());
            }
            self.party.push(CPartyRow { target, party, anchor, invites, reqs });
        }
        let mut notices: Vec<String> = Vec::new();
        for row in self.party.iter() {
            let prev = old.iter().find(|o| o.0 == row.target);
            if row.target != self.me {
                // invites aimed at me ride the inviter's anchor row
                for inv in row.invites.iter() {
                    if *inv == self.me {
                        let seen = prev
                            .map(|o| o.1.iter().any(|t| *t == self.me))
                            .unwrap_or(false);
                        if !seen {
                            let nm = self
                                .players
                                .iter()
                                .find(|p| p.id == row.target)
                                .map(|p| p.name.clone())
                                .unwrap_or_else(|| "?".into());
                            notices.push(format!("{nm} invited you - press P for the party panel"));
                        }
                    }
                }
            } else {
                // join requests aimed at me as leader ride my own row
                for rq in row.reqs.iter() {
                    let seen = prev.map(|o| o.2.contains(rq)).unwrap_or(false);
                    if !seen {
                        let nm = self
                            .players
                            .iter()
                            .find(|p| p.id == *rq)
                            .map(|p| p.name.clone())
                            .unwrap_or_else(|| "?".into());
                        notices.push(format!("{nm} asks to join - press P for the party panel"));
                    }
                }
            }
        }
        for text in notices {
            self.party_notice(text);
        }
    }

    fn party_notice(&mut self, text: String) {
        // newest last; the banner draw keeps the newest few on screen
        self.party_notices.push(CPartyNotice { text, t: self.t + 8.0 });
        if self.party_notices.len() > 6 {
            self.party_notices.remove(0);
        }
    }

    fn apply_auth_result(&mut self, p: &[u8]) {
        let mut r = R::new(p);
        let _sub = r.u8();
        let ok = r.u8();
        let code = r.u8();
        let user = r.strf(24);
        let msg = r.strf(48);
        self.auth_msg = if msg.is_empty() {
            match code {
                AUTH_OK => String::new(),
                AUTH_TAKEN => "that username is taken".into(),
                AUTH_NO_ACCOUNT => "no such account".into(),
                AUTH_BAD_PASSWORD => "wrong password".into(),
                AUTH_PASSWORD_SHORT => "password: 4+ chars".into(),
                AUTH_CONFIRM_MISMATCH => "passwords do not match".into(),
                AUTH_BAD_NAME => "username: 3-20 chars [A-Z0-9-_]".into(),
                AUTH_NO_DB => "server has no database".into(),
                _ => "authentication failed".into(),
            }
        } else {
            msg
        };
        if ok != 0 {
            self.signed_in = true;
            self.signed_in_as = user;
            // Commit the session credentials: a kick or a drop unbinds the
            // account server-side, and the fresh socket re-signs in with
            // these (send_socket_open) so the list comes back owner-filtered.
            // account_pass is still the freshly typed password here (it is
            // cleared below); a session resume leaves it empty and keeps the
            // stored one.
            self.session_user = self.signed_in_as.clone();
            if !self.account_pass.is_empty() {
                self.session_pass=self.account_pass.clone();
            }
            self.account_name.clear();
            self.account_pass.clear();
            self.account_confirm.clear();
            self.auth_field = 0;
            // Pull THIS account's character list; M_CREA_LIST flips the scene.
            self.send_select_chars();
        } else {
            self.signed_in = false;
            // jump to the field the error is about
            self.auth_field = if code == AUTH_BAD_PASSWORD { 1 } else { 0 };
        }
    }

    fn apply_full(&mut self, p: &[u8]) {
        let mut r = R::new(p);
        let sub = r.u8();
        // The first byte tells us what kind of frame this is:
        // sub=0: zone bundle header (zone id + map dimensions)
        // sub=1: map chunk (32 rows of per-tile biome/solid/deco)
        // sub=2: zone statics (portals, resource nodes, NPCs)
        // sub=3: self data (level, inventory, equipment, chest, quests)
        if sub == 0 {
            // Zone bundle header: always (re)allocate the map buffers.
            // The header marks the start of a fresh bundle for `zone`,
            // so the client must learn the zone here — without this,
            // joining a saved character in a non-zero zone leaves
            // self.zone at 0, every chunk/static is skipped, and the
            // world renders empty with the camera stranded at (0,0).
            let zone = r.u32();
            let w = r.i32();
            let h = r.i32();
            let _ = r.u16();
            self.zone = zone;
            self.map_w = w;
            self.map_h = h;
            let n = (w * h).max(0) as usize;
            self.biome = vec![0u8; n];
            self.solid = vec![0u8; n];
            self.deco = vec![0u8; n];
            self.portals.clear();
            self.npcs.clear();
            self.nodes.clear();
            self.bags.clear();
        } else if sub == 1 {
            // Map chunk: 32 rows of per-tile biome/solid/deco. The header
            // (sub=0) already allocated biome/solid/deco for this zone.
            let _zone = r.u32();
            let r0 = r.u16() as i32;
            let w = self.map_w.max(0);
            let h = self.map_h;
            for ry in r0..((r0 + 32).min(h)) {
                for rx in 0..w {
                    let i = (ry * w + rx) as usize;
                    let b = r.u8();
                    let so = r.u8();
                    let de = r.u8();
                    if i < self.biome.len() {
                        self.biome[i] = b;
                        self.solid[i] = so;
                        self.deco[i] = de;
                    }
                }
            }
        } else if sub == 2 {
            // Zone statics: portals, resource nodes, NPCs.
            let _zone = r.u32();
            let np = r.u32() as usize;
            for _ in 0..np {
                let x = r.i32();
                let y = r.i32();
                let target = r.u32();
                self.portals.push((x, y, target));
            }
            let nn = r.u32() as usize;
            for _ in 0..nn {
                let id = r.u32();
                let x = r.i32();
                let y = r.i32();
                let ty = r.u8();
                let uses = r.u32();
                self.nodes.push(CNode { id, x, y, ty, uses });
            }
            let nq = r.u32() as usize;
            for _ in 0..nq {
                let id = r.u32();
                let name = r.strf(20);
                let role = r.strf(24);
                let x = r.f32();
                let y = r.f32();
                self.npcs.push(CNpc { id, name, role, x, y });
            }
            // loot bags (full list — the zone bundle is the join snapshot)
            let nb = r.u32() as usize;
            for _ in 0..nb {
                let id = r.u32();
                let zone = r.u32();
                let x = r.f32();
                let y = r.f32();
                let kind = r.u8();
                let n_items = r.u16() as usize;
                let mut items = Vec::with_capacity(n_items);
                for _ in 0..n_items {
                    items.push(CItem::from(&decode_item(&mut r)));
                }
                self.bags.push(CBag { id, zone, x, y, kind, items });
            }
        } else if sub == 3 {
            // Self data: pid, name, cls, level, xp, gold, tier, inventory,
            // equipment, chest, quests. apply_self parses exactly this shape,
            // stores every field on the client and flips `connected` — the
            // flag draw_frame checks to leave the title screen. The old inline
            // parser read the same bytes but discarded the scalars into
            // locals, so `connected` never flipped and the client sat on the
            // login screen forever.
            self.apply_self(r);
        }
    }

    fn apply_self(&mut self, mut r: R) {
        let pid = r.u32();
        self.me = pid;
        self.name = r.strf(32);
        self.cls = r.u8() as u32;
        self.level = r.u32();
        self.xp = r.u32();
        self.gold = r.u32();
        self.tier = r.u32();
        self.hp = r.f32();
        self.maxhp = r.f32();
        self.mp = r.f32();
        self.maxmp = r.f32();
        let ni = r.u32() as usize;
        self.inv.clear();
        for _ in 0..ni {
            self.inv.push(CItem::from(&decode_item(&mut r)));
        }
        let ne = r.u32() as usize;
        self.eq.clear();
        for _ in 0..ne {
            match r.u8() {
                1 => self.eq.push(Some(CItem::from(&decode_item(&mut r)))),
                _ => self.eq.push(None),
            }
        }
        let nc = r.u32() as usize;
        self.chest.clear();
        for _ in 0..nc {
            self.chest.push(CItem::from(&decode_item(&mut r)));
        }
        let nq = r.u32() as usize;
        self.quests.clear();
        for _ in 0..nq {
            let key = r.strf(24);
            let status = r.u8();
            let count = r.u32();
            self.quests.push(CQuest { key, status, count });
        }
        self.connected = true;
    }

    fn apply_ent_upd(&mut self, p: &[u8]) {
        let mut r = R::new(p);
        // players
        let n = r.u32() as usize;
        self.players.clear();
        for _ in 0..n {
            let id = r.u32();
            let name = r.strf(32);
            let cls = r.u8() as u32;
            let zone = r.u32();
            let level = r.u8() as u32;
            let x = r.f32();
            let y = r.f32();
            let hp = r.u16() as f32;
            let maxhp = r.u16().max(1) as f32;
            let mp = r.u16() as f32;
            let maxmp = r.u16().max(1) as f32;
            let gold = r.u32();
            let xp = r.u32();
            let facing = r.f32();
            let flags = r.u8();
            let target = r.u32();
            let max_ench = r.u8() as u32;
            let mount = r.u8();
            let running = r.u8() != 0;
            let anim = r.u8();
            let cd0 = r.f32();
            let cd1 = r.f32();
            let cd2 = r.f32();
            let party = r.u32();
            self.players.push(CPlayer {
                id, name, cls, zone, level, x, y,
                hp, maxhp, mp, maxmp, gold, xp, facing,
                dead: flags & 1 != 0,
                bot: flags & 2 != 0,
                gm: flags & 4 != 0,
                combo: flags & 8 != 0,
                target,
                max_ench,
                mount,
                running,
                anim,
                ab_cd: [cd0, cd1, cd2],
                party,
            });
        }
        // monsters
        let n = r.u32() as usize;
        self.monsters.clear();
        for _ in 0..n {
            let id = r.u32();
            let key = r.strf(24);
            let zone = r.u32();
            let x = r.f32();
            let y = r.f32();
            let hp = r.u16() as f32;
            let maxhp = r.u16().max(1) as f32;
            let level = r.u8() as u32;
            let size = r.u8() as f32 / 10.0;
            let flags = r.u8();
            let target = r.u32();
            self.monsters.push(CMonster {
                id, key, zone, x, y, hp, maxhp, level, size,
                boss: flags & 1 != 0,
                enraged: flags & 2 != 0,
                ranged: flags & 4 != 0,
                humanoid: flags & 8 != 0,
                target,
            });
        }
        // projectiles
        let n = r.u32() as usize;
        self.projs.clear();
        for _ in 0..n {
            let x = r.f32();
            let y = r.f32();
            let is_mon = r.u8() != 0;
            self.projs.push((x, y, is_mon));
        }
        // ground items
        let n = r.u32() as usize;
        self.ground.clear();
        for _ in 0..n {
            let zone = r.u32();
            let x = r.f32();
            let y = r.f32();
            let it = CItem::from(&decode_item(&mut r));
            self.ground.push(CGround { zone, x, y, item: it });
        }
        // buildings
        let n = r.u32() as usize;
        self.buildings.clear();
        for _ in 0..n {
            let _zone = r.u32();
            let x = r.i32();
            let y = r.i32();
            let kind = r.u8();
            let owner = r.u32();
            let hp = r.u16() as f32;
            self.buildings.push(CBuilding { x, y, kind, owner, hp });
        }
        // loot bags — dirty-flagged: 1 = a fresh full list follows (clear +
        // repopulate), 0 = unchanged, keep the client's copy
        let bags_dirty = r.u8() != 0;
        if bags_dirty {
            let n = r.u32() as usize;
            self.bags.clear();
            for _ in 0..n {
                let id = r.u32();
                let zone = r.u32();
                let x = r.f32();
                let y = r.f32();
                let kind = r.u8();
                let n_items = r.u16() as usize;
                let mut items = Vec::with_capacity(n_items);
                for _ in 0..n_items {
                    items.push(CItem::from(&decode_item(&mut r)));
                }
                self.bags.push(CBag { id, zone, x, y, kind, items });
            }
        }
    }

    // ----- events -> chat + vfx ---------------------------------------------
    fn my_entity(&self, id: u32) -> Option<(f32, f32)> {
        if let Some(p) = self.players.iter().find(|p| p.id == id) {
            if p.zone == self.zone {
                return Some((p.x, p.y));
            }
            return None;
        }
        if let Some(m) = self.monsters.iter().find(|m| m.id == id) {
            if m.zone == self.zone {
                return Some((m.x, m.y));
            }
            return None;
        }
        None
    }

    pub fn apply_event(&mut self, ev: &SimEvent) {
        use SimEvent as E;
        match ev {
            E::Damage { src, dst, amount, crit, .. } => {
                let _ = src;
                if let Some((x, y)) = self.my_entity(*dst) {
                    let c = if *crit { rgba(255, 210, 60, 255) } else { rgba(255, 90, 70, 255) };
                    self.fx.text(x, y - 10.0, &format!("{}", amount), c, *crit);
                    self.fx.burst(x, y, if *crit { 10 } else { 5 }, if *crit { rgba(255, 200, 60, 255) } else { rgba(255, 70, 50, 255) }, 40.0, 0.4);
                    if *dst == self.me {
                        self.fx.shake = self.fx.shake.max(if *crit { 6.0 } else { 3.0 });
                    }
                }
            }
            E::Kill { mon, key, killer, gold, xp } => {
                let pos = self.my_entity(*mon);
                if let Some((x, y)) = pos {
                    self.fx.burst(x, y, 18, rgba(220, 220, 230, 255), 70.0, 0.7);
                }
                if *killer == self.me {
                    if let Some((x, y)) = pos {
                        self.fx.text(x, y - 20.0, &format!("+{gold}g +{xp}xp"), rgba(255, 220, 80, 255), false);
                    }
                    self.fx.flash(rgba(255, 220, 80, 255), 0.15);
                }
                let _ = key;
            }
            E::Loot { x, y, name, rarity, count } => {
                let c = *rarity_color(rarity);
                self.fx.text(*x, *y - 8.0, &format!("+{} {}", count, name), c, false);
            }
            E::BagDrop { id, killer, x, y } => {
                let _ = id;
                self.fx.burst(*x, *y, 12, rgba(255, 215, 90, 255), 40.0, 0.6);
                // the kill piled its drops into a loot bag — show the loot
                // panel to the killer so the pile is visible and tappable
                if *killer == self.me && self.scene == Scene::World {
                    self.panel = 10;
                }
            }
            E::LootOpen { id, name, slot, rarity, party: _, x, y } => {
                // a party kill opened a loot-roll window: remember it; the
                // deadline counts down locally, the server resolves or expires
                self.open_rolls.retain(|r| r.id != *id);
                self.open_rolls.push(OpenRoll { id: *id, name: name.clone(), slot: *slot, rarity: *rarity, deadline: self.t + 15.0, x: *x, y: *y });
            }
            E::LootDone { id, winner, wname, name } => {
                self.open_rolls.retain(|r| r.id != *id);
                if *winner == 0 {
                    self.chat(rgba(255, 200, 90, 255), &format!("Loot roll {name}: left on the ground"));
                } else {
                    self.chat(rgba(255, 215, 90, 255), &format!("Loot roll {name}: {wname} wins"));
                }
            }
            E::LevelUp { id, level } => {
                if *id == self.me {
                    self.fx.flash(rgba(120, 255, 180, 255), 0.5);
                    self.fx.burst(self.cam_x, self.cam_y, 30, rgba(120, 255, 180, 255), 90.0, 1.0);
                    self.fx.text(self.cam_x, self.cam_y - 20.0, &format!("LEVEL {level}!"), rgba(120, 255, 180, 255), true);
                    self.chat(rgba(120, 255, 180, 255), &format!("You are now level {level}!"));
                }
            }
            E::Chat { from, text, chan, target } => {
                // the sender's name when they're on the server mirror; a stored
                // PM (from = 0) falls back to its target = the sender's name
                let name = self
                    .players
                    .iter()
                    .find(|p| p.id == *from)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| if !target.is_empty() { target.clone() } else { "?".into() });
                let (col, s) = match *chan {
                    lf_net::CHAT_GENERAL => (
                        if *from == self.me { rgba(160, 220, 255, 255) } else { rgba(225, 225, 235, 255) },
                        format!("[{name}] {text}"),
                    ),
                    lf_net::CHAT_PARTY => (rgba(120, 220, 140, 255), format!("[PARTY] {name}: {text}")),
                    lf_net::CHAT_GLOBAL => (rgba(230, 190, 80, 255), format!("[GLOBAL] {name}: {text}")),
                    lf_net::CHAT_FRIENDS => (rgba(120, 180, 230, 255), format!("[FRIENDS] {name}: {text}")),
                    _ => (rgba(230, 130, 180, 255), format!("[PM] {name}: {text}")),
                };
                self.chat_line(*chan, col, &s);
            }
            E::System { text } => self.chat(rgba(255, 200, 90, 255), text),
            E::Gm { text } => self.chat(rgba(255, 120, 120, 255), &format!("[GM] {text}")),
            E::QuestProg { id, key, n } => {
                if *id == self.me {
                    if let Some(q) = self.quests.iter_mut().find(|q| q.key == *key) {
                        q.count = *n;
                    }
                    self.chat(rgba(180, 220, 255, 255), &format!("Quest progress: {key} ({n})"));
                }
            }
            E::QuestReady { id, key } => {
                if *id == self.me {
                    if let Some(q) = self.quests.iter_mut().find(|q| q.key == *key) {
                        q.status = 2;
                    }
                    self.chat(rgba(120, 255, 180, 255), "Quest ready to turn in!");
                }
            }
            E::QuestDone { id, key, gold, xp } => {
                if *id == self.me {
                    if let Some(q) = self.quests.iter_mut().find(|q| q.key == *key) {
                        q.status = 3;
                    }
                    self.chat(rgba(255, 220, 80, 255), &format!("Quest complete {key}: +{gold}g +{xp}xp"));
                    self.fx.flash(rgba(255, 220, 80, 255), 0.3);
                }
            }
            E::Boss { phase, x, y, name } => {
                self.boss_active = *phase != 3;
                match phase {
                    0 => {
                        self.boss_countdown = 45.0;
                        self.chat(rgba(255, 80, 80, 255), &format!("A WORLD BOSS is approaching: {name}!"));
                        self.fx.flash(rgba(255, 0, 0, 255), 0.4);
                    }
                    1 => {
                        self.chat(rgba(255, 80, 80, 255), &format!("{name} has arrived!"));
                        self.fx.burst(*x, *y, 24, rgba(255, 60, 60, 255), 100.0, 1.0);
                    }
                    2 => self.chat(rgba(255, 80, 80, 255), &format!("{name} is ENRAGED!")),
                    _ => self.chat(rgba(120, 255, 180, 255), &format!("{name} was slain!")),
                }
            }
            E::Craft { id, name } => {
                if *id == self.me {
                    self.chat(rgba(180, 220, 255, 255), &format!("Crafted {name}"));
                }
            }
            E::Enchant { ok, lv, destroyed, name, .. } => {
                if *destroyed {
                    self.chat(rgba(255, 80, 80, 255), &format!("{name} was DESTROYED in enchanting!"));
                    self.fx.flash(rgba(255, 0, 0, 255), 0.4);
                } else if *ok {
                    self.chat(rgba(200, 120, 255, 255), &format!("{name} is now +{lv}"));
                    self.fx.flash(rgba(200, 120, 255, 255), 0.3);
                } else {
                    self.chat(rgba(255, 200, 90, 255), &format!("Enchant failed on {name}"));
                }
            }
            E::Gather { pct, name, done, .. } => {
                if *done {
                    self.chat(rgba(180, 220, 180, 255), &format!("Gathered {name}"));
                } else if *pct % 25 == 0 {
                    self.chat(rgba(150, 200, 150, 255), &format!("Gathering {name} {pct}%"));
                }
            }
            E::Death { id } => {
                if *id == self.me {
                    self.fx.flash(rgba(0, 0, 0, 255), 0.6);
                }
            }
            E::Respawn { id } => {
                if *id == self.me {
                    self.fx.flash(rgba(255, 255, 255, 255), 0.3);
                }
            }
            E::Heal { id, amount } => {
                if let Some((x, y)) = self.my_entity(*id) {
                    self.fx.text(x, y - 10.0, &format!("+{amount}"), rgba(120, 255, 120, 255), false);
                }
            }
            E::Ability { id, slot } => {
                if *id == self.me {
                    if let Some((x, y)) = self.my_entity(*id) {
                        let c = match slot { 0 => rgba(255, 160, 60, 255), 1 => rgba(90, 180, 255, 255), _ => rgba(200, 120, 255, 255) };
                        self.fx.burst(x, y, 14, c, 60.0, 0.5);
                    }
                }
            }
            E::ItemUse { id, name } => {
                if *id == self.me {
                    self.chat(rgba(180, 220, 255, 255), &format!("Used {name}"));
                }
            }
            E::Portal { id, zone } => {
                if *id == self.me {
                    self.zone = *zone;
                    self.fx.flash(rgba(120, 120, 255, 255), 0.4);
                    self.chat(rgba(120, 120, 255, 255), "You step through the portal...");
                }
            }
            E::Pickup { id, name, count, rarity } => {
                if *id == self.me {
                    let c = *rarity_color(rarity);
                    self.chat(c, &format!("Picked up {} {}", count, name));
                }
            }
            E::Warn { id, text } => {
                if *id == self.me {
                    self.chat(rgba(255, 120, 120, 255), &format!("[WARN] {text}"));
                }
            }
            E::Join { name, .. } => self.chat(rgba(150, 150, 170, 255), &format!("{name} joined the world")),
            E::Leave { .. } => {}
            E::SaveOk { id } => {
                if *id == self.me {
                    self.chat(rgba(120, 255, 180, 255), "Progress saved.");
                }
            }
            _ => {}
        }
    }

    fn chat(&mut self, color: u32, text: &str) {
        self.chat_line(255, color, text);
    }

    /// Push a chat line tagged to a channel (255 = system/notice, shown on
    /// every chat-panel tab).
    pub fn chat_line(&mut self, chan: u8, color: u32, text: &str) {
        self.chat_lines.push(ChatLine { chan, col: color, text: text.to_string() });
        if self.chat_lines.len() > 50 {
            self.chat_lines.remove(0);
        }
    }

    // ----- per-frame update ---------------------------------------------------
    /// Advance client simulation: camera, fx, ping. `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        self.t += dt;
        self.fx.update(dt);
        // ability cooldowns tick locally between snapshots: the server is the
        // authority but only re-sends ab_cd on ENT_UPD, and the HUD needs a
        // per-frame countdown
        if let Some(p) = self.players.iter_mut().find(|p| p.id == self.me) {
            for cd in p.ab_cd.iter_mut() {
                *cd = (*cd - dt).max(0.0);
            }
        }
        // loot-roll windows: drop ones whose local deadline passed (the server
        // resolves or expires them; LootDone removes them normally)
        self.open_rolls.retain(|r| r.deadline > self.t);
        // camera follows self
        if let Some(p) = self.players.iter().find(|p| p.id == self.me) {
            let tx = p.x * TILE as f32;
            let ty = p.y * TILE as f32;
            let k = (dt * 9.0).min(1.0);
            self.cam_x += (tx - self.cam_x) * k;
            self.cam_y += (ty - self.cam_y) * k;
        }
        if self.boss_active && self.boss_countdown > 0.0 {
            self.boss_countdown -= dt;
        }
        // periodic ping
        self.ping_t += dt;
        if self.ping_t > 2.0 {
            self.ping_t = 0.0;
            self.send_ping();
        }
        // movement -> wire
        let dx = self.move_dir.0.round() as i8;
        let dy = self.move_dir.1.round() as i8;
        self.send_move(dx, dy);
        // attack edge
        if self.lmb_edge {
            self.lmb_edge = false;
            if self.panel == 0 && self.me != 0 {
                // nearest monster OR player within 3.5 — AI players can be
                // attacked (and answer back), so they share the pick; a
                // party-mate is not picked: no friendly fire inside a party
                let me_p = self.players.iter().find(|p| p.id == self.me);
                let target = match me_p {
                    Some(mp) => {
                        let mut best: Option<(f32, u32)> = None;
                        for m in self.monsters.iter().filter(|m| m.zone == mp.zone && m.hp > 0.0) {
                            let d = ((m.x - mp.x).powi(2) + (m.y - mp.y).powi(2)).sqrt();
                            if d <= 3.5 && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                                best = Some((d, m.id));
                            }
                        }
                        for p2 in self.players.iter().filter(|p2| p2.zone == mp.zone && !p2.dead && p2.id != self.me && !(p2.party != 0 && p2.party == mp.party)) {
                            let d = ((p2.x - mp.x).powi(2) + (p2.y - mp.y).powi(2)).sqrt();
                            if d <= 3.5 && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                                best = Some((d, p2.id));
                            }
                        }
                        best.map(|(_, id)| id).unwrap_or(0)
                    }
                    None => 0,
                };
                self.send_attack(target);
            }
        }
        if self.rmb_edge {
            self.rmb_edge = false;
            // right click: interact with nearest npc/node/portal
            if self.panel == 0 && self.me != 0 {
                let me_p = self.players.iter().find(|p| p.id == self.me).cloned();
                if let Some(mp) = me_p {
                    let mut best: Option<(f32, u32)> = None;
                    for n in &self.npcs {
                        let d = ((n.x - mp.x).powi(2) + (n.y - mp.y).powi(2)).sqrt();
                        if d < 2.5 && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                            best = Some((d, n.id));
                        }
                    }
                    // ground drops nearby: RMB opens the loot panel for them
                    // too — the walk-over pickup still works, but the panel is
                    // how you SEE the pile (the same LIST the mobile LOOT button
                    // opens) and TAKE it with one tap. This is also how a party
                    // roll everyone PASSed shows up: it resolves to the ground.
                    for g in &self.ground {
                        if g.zone == mp.zone {
                            let d = ((g.x - mp.x).powi(2) + (g.y - mp.y).powi(2)).sqrt();
                            if d < 2.5 {
                                self.panel = 10;
                                break;
                            }
                        }
                    }
                    // treasure nearby: RMB opens the loot panel for it
                    for b in &self.bags {
                        if b.zone == mp.zone {
                            let d = ((b.x - mp.x).powi(2) + (b.y - mp.y).powi(2)).sqrt();
                            if d < 2.5 {
                                self.panel = 10;
                                break;
                            }
                        }
                    }
                    // party loot rolls nearby: RMB opens the loot panel for them
                    // too — the roll system decides who takes them, the panel shows
                    // them (plus any item everyone PASSed, which resolves to ground)
                    for r in &self.open_rolls {
                        let d = ((r.x - mp.x).powi(2) + (r.y - mp.y).powi(2)).sqrt();
                        if d < 2.5 {
                            self.panel = 10;
                            break;
                        }
                    }
                    if let Some((_, id)) = best {
                        self.send_interact(id);
                    }
                }
            }
        }
        if self.kicked.is_empty() && !self.connected {
            // still connecting — do nothing
        }
    }

    /// Best target id for the crosshair at screen pixel (mx, my).
    pub fn pick_target(&self, mx: i32, my: i32, vw: i32, vh: i32) -> u32 {
        let wx = (mx + self.cam_x as i32 - vw / 2) / TILE;
        let wy = (my + self.cam_y as i32 - vh / 2) / TILE;
        let mut best: Option<(f32, u32)> = None;
        for m in &self.monsters {
            if m.zone != self.zone || m.hp <= 0.0 {
                continue;
            }
            let d = ((m.x - wx as f32).powi(2) + (m.y - wy as f32).powi(2)).sqrt();
            if d < 1.5 && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                best = Some((d, m.id));
            }
        }
        // players too — the crosshair can pick AI players (they answer back);
        // party-mates are skipped, matching the attack pick
        let my_party = self.players.iter().find(|p| p.id == self.me).map(|p| p.party).unwrap_or(0);
        for p in &self.players {
            if p.zone != self.zone || p.dead || p.id == self.me || (p.party != 0 && p.party == my_party) {
                continue;
            }
            let d = ((p.x - wx as f32).powi(2) + (p.y - wy as f32).powi(2)).sqrt();
            if d < 1.5 && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                best = Some((d, p.id));
            }
        }
        best.map(|(_, id)| id).unwrap_or(0)
    }

    /// my player (for rendering)
    pub fn my(&self) -> Option<&CPlayer> {
        self.players.iter().find(|p| p.id == self.me)
    }
}

/// rarity 0..5 -> color
pub fn rarity_color(r: &u32) -> &u32 {
    static COLORS: [u32; 6] = [
        0xFFFFFFFF, // white
        0xFF44FF44, // green
        0xFF4488FF, // blue
        0xFFFF8844, // orange
        0xFFBB44FF, // purple
        0xFFFF44AA, // legendary pink
    ];
    COLORS.get(*r as usize).unwrap_or(&COLORS[0])
}

// keep HashMap import alive (used by future party lists)
#[allow(dead_code)]
fn _hmap_keep() -> HashMap<u32, u32> {
    HashMap::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tx queue -> (msg id, payload)
    fn frames(c: &Client) -> Vec<(u16, Vec<u8>)> {
        c.tx
            .iter()
            .map(|f| {
                let id = u16::from_le_bytes([f[0], f[1]]);
                (id, f[4..].to_vec())
            })
            .collect()
    }

    #[test]
    fn confirm_creation_rejects_blank_name() {
        let mut c = Client::default();
        c.creation_name_input = "   ".into();
        c.confirm_creation();
        assert!(!c.creation_err.is_empty());
        assert!(c.tx.is_empty());
    }

    #[test]
    fn confirm_creation_accepts_a_25_char_name() {
        let mut c = Client::default();
        // 25 chars — exactly the server's name limit
        c.creation_name_input = "NegativeParticleDetection".into();
        c.confirm_creation();
        assert!(c.creation_err.is_empty());
        let f = frames(&c);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, M_CREA_REQ);
        // name field: strf(32) at payload offset 1 (after the sub_id byte)
        assert_eq!(&f[0].1[1..33], b"NegativeParticleDetection\0\0\0\0\0\0\0");
    }

    #[test]
    fn confirm_creation_rejects_over_length_names() {
        let mut c = Client::default();
        // 26 chars — over the server's 25-char limit: the message shows on the
        // creation screen instead of the socket being kicked ("bad name")
        c.creation_name_input = "NegativeParticleDetections".into();
        c.confirm_creation();
        assert!(!c.creation_err.is_empty());
        assert!(c.tx.is_empty());
    }

    #[test]
    fn confirm_creation_rejects_a_taken_name() {
        let mut c = Client::default();
        // the account already owns a character with this name — the check is
        // case-insensitive, "hero" and "Hero" are the same name
        c.selection_chars.push(CharDef {
            name: "Hero".into(),
            cls: 0,
            level: 1,
            gm: false,
            race: 0,
            stats: (50, 50, 50, 50, 50, 50, 50, 50, 50),
        });
        c.creation_name_input = "hero".into();
        c.confirm_creation();
        assert_eq!(c.creation_err, "name: already taken");
        assert!(c.tx.is_empty());
    }

    #[test]
    fn confirm_creation_rejects_an_empty_name() {
        let mut c = Client::default();
        // nothing typed: the form must not fall back to char_name/"adventurer"
        c.creation_name_input = "".into();
        c.confirm_creation();
        assert_eq!(c.creation_err, "name: required");
        assert!(c.tx.is_empty());
    }

    #[test]
    fn send_socket_open_resumes_a_live_session() {
        let mut c = Client::default();
        c.scene = Scene::Selection;
        c.session_user = "hero".into();
        c.session_pass = "***".into();
        c.send_socket_open();
        let f = frames(&c);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, M_LOGIN);
        // user strf(24): payload offset 1 carries the account name
        assert_eq!(&f[0].1[1..5], b"hero");
    }

    #[test]
    fn send_socket_open_requests_the_list_without_a_session() {
        let mut c = Client::default();
        c.scene = Scene::Login;
        c.send_socket_open();
        let f = frames(&c);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, M_CREA_SEL);
    }

    #[test]
    fn auth_ok_commits_the_session_credentials() {
        let mut c = Client::default();
        c.account_name = "hero".into();
        c.account_pass = "***".into();
        let mut w = W::new();
        w.u8(0); // sub
        w.u8(1); // ok
        w.u8(0); // code
        w.strf("hero", 24);
        w.strf("", 48);
        c.apply_auth_result(&w.b);
        assert!(c.signed_in);
        assert_eq!(c.session_user, "hero");
        assert_eq!(c.session_pass, "***");
        // the post-auth list request went out
        assert!(frames(&c).iter().any(|(id, _)| *id == M_CREA_SEL));
    }

    #[test]
    fn log_out_clears_the_session() {
        let mut c = Client::default();
        c.session_user = "hero".into();
        c.session_pass = "***".into();
        c.log_out();
        assert!(c.session_user.is_empty());
        assert!(c.session_pass.is_empty());
    }

    fn rider(c: &mut Client) {
        c.me = 7;
        c.players.push(CPlayer {
            id: 7, name: "hero".into(), cls: 0, zone: 0, level: 1, x: 0.0, y: 0.0,
            hp: 1.0, maxhp: 1.0, mp: 1.0, maxmp: 1.0, gold: 0, xp: 0, facing: 0.0,
            dead: false, bot: false, gm: false, combo: false, target: 0, max_ench: 0,
            mount: 0, running: false, anim: 0,
            ab_cd: [0.0; 3], party: 0,
        });
    }

    #[test]
    fn toggle_mount_cycles_foot_horse_dismount() {
        let mut c = Client::default();
        rider(&mut c);
        // on foot -> horse
        c.toggle_mount();
        let f = frames(&c);
        assert_eq!(f.last().unwrap().0, M_MOUNT);
        assert_eq!(f.last().unwrap().1[0], 1);
        // server echo: now riding -> next tap dismounts
        c.players[0].mount = 1;
        c.toggle_mount();
        let f = frames(&c);
        assert_eq!(f.last().unwrap().0, M_MOUNT);
        assert_eq!(f.last().unwrap().1[0], 0);
    }

    #[test]
    fn toggle_run_flips_the_flag() {
        let mut c = Client::default();
        rider(&mut c);
        c.toggle_run();
        let f = frames(&c);
        assert_eq!(f.last().unwrap().0, M_RUN);
        assert_eq!(f.last().unwrap().1[0], 1);
        c.players[0].running = true;
        c.toggle_run();
        assert_eq!(frames(&c).last().unwrap().1[0], 0);
    }

    #[test]
    fn send_loot_sends_an_empty_frame() {
        let mut c = Client::default();
        rider(&mut c);
        c.send_loot();
        let f = frames(&c);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, M_LOOT);
        assert!(f[0].1.is_empty());
    }

    #[test]
    fn send_loot_bag_sends_the_bag_id() {
        let mut c = Client::default();
        rider(&mut c);
        c.send_loot_bag(910);
        let f = frames(&c);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, M_LOOT_BAG);
        assert_eq!(&f[0].1[..], &910u32.to_le_bytes()[..]);
    }

    #[test]
    fn party_senders_carry_their_payloads() {
        let mut c = Client::default();
        rider(&mut c);
        c.send_party_req(7);
        c.send_party_res(8, true);
        c.send_party_inv_res(9, false);
        c.send_party_kick(11);
        c.send_loot_roll(10, 2);
        let f = frames(&c);
        assert_eq!(f.len(), 5);
        assert_eq!(f[0].0, M_PARTY_REQ);
        assert_eq!(&f[0].1[..], &7u32.to_le_bytes()[..]);
        let mut want = Vec::new();
        want.extend(8u32.to_le_bytes());
        want.push(1);
        assert_eq!(f[1].0, M_PARTY_RES);
        assert_eq!(&f[1].1[..], &want[..]);
        let mut want = Vec::new();
        want.extend(9u32.to_le_bytes());
        want.push(0);
        assert_eq!(f[2].0, M_PARTY_INV_RES);
        assert_eq!(&f[2].1[..], &want[..]);
        let mut want = Vec::new();
        want.extend(11u32.to_le_bytes());
        assert_eq!(f[3].0, M_PARTY_KICK);
        assert_eq!(&f[3].1[..], &want[..]);
        let mut want = Vec::new();
        want.extend(10u32.to_le_bytes());
        want.push(2);
        assert_eq!(f[4].0, M_LOOT_ROLL);
        assert_eq!(&f[4].1[..], &want[..]);
    }

    #[test]
    fn party_notices_announce_new_invites_and_requests() {
        let mut c = Client::default();
        c.me = 1;
        // one snapshot: my row carries a request (2), player 2's row invites me
        let mut w = W::new();
        w.u16(2);
        w.u32(1); // target: me
        w.u32(0); // party: solo
        w.u32(1); // anchor
        w.u32(0); // invites: none
        w.u32(1); // reqs: [2]
        w.u32(2);
        w.u32(2); // target: player 2
        w.u32(2); // party
        w.u32(2); // anchor
        w.u32(1); // invites: [me]
        w.u32(1);
        w.u32(0); // reqs: none
        c.apply(M_PARTY_STATE, &w.b);
        assert_eq!(c.party_notices.len(), 2, "the request and the invite each announce");
        // the same snapshot again: nothing new
        c.apply(M_PARTY_STATE, &w.b);
        assert_eq!(c.party_notices.len(), 2, "a repeated snapshot re-announces nothing");
        // a third player asks to join too
        let mut w = W::new();
        w.u16(2);
        w.u32(1); // target: me
        w.u32(0); // party: solo
        w.u32(1); // anchor
        w.u32(0); // invites: none
        w.u32(2); // reqs: [2, 3]
        w.u32(2);
        w.u32(3);
        w.u32(2); // target: player 2
        w.u32(2); // party
        w.u32(2); // anchor
        w.u32(1); // invites: [me]
        w.u32(1);
        w.u32(0); // reqs: none
        c.apply(M_PARTY_STATE, &w.b);
        assert_eq!(c.party_notices.len(), 3, "the new request announces");
    }

    #[test]
    fn party_state_frame_replaces_the_party_table() {
        let mut c = Client::default();
        let mut w = W::new();
        w.u16(2);
        w.u32(1); // target
        w.u32(1); // party
        w.u32(1); // anchor
        w.u32(1); // invites: [2]
        w.u32(2);
        w.u32(0); // reqs: none
        w.u32(2); // target
        w.u32(1); // party
        w.u32(1); // anchor
        w.u32(0); // invites
        w.u32(1); // reqs: [1]
        w.u32(1);
        c.apply(M_PARTY_STATE, &w.b);
        assert_eq!(c.party.len(), 2);
        assert_eq!(c.party[0].target, 1);
        assert_eq!(c.party[0].invites, vec![2]);
        assert!(c.party[0].reqs.is_empty());
        assert_eq!(c.party[1].reqs, vec![1]);
    }

    #[test]
    fn ab_cd_ticks_down_and_loot_rolls_expire() {
        let mut c = Client::default();
        rider(&mut c);
        c.players[0].ab_cd = [3.0, 2.0, 1.0];
        c.open_rolls.push(OpenRoll { id: 1, name: "x".into(), slot: 0, rarity: 0, deadline: c.t + 1.0, x: 0.0, y: 0.0 });
        c.update(0.5);
        assert!((c.players[0].ab_cd[0] - 2.5).abs() < 1e-4);
        assert_eq!(c.open_rolls.len(), 1);
        c.update(3.0);
        assert!(c.players[0].ab_cd[0] <= 1e-6, "clamped at 0, not negative");
        assert!(c.open_rolls.is_empty(), "the deadline passed -> pruned");
    }

    #[test]
    fn toggles_without_a_character_send_nothing() {
        let mut c = Client::default();
        c.me = 0;
        c.toggle_mount();
        c.toggle_run();
        assert!(c.tx.is_empty());
    }

    /// the attack pick includes players: an AI player within 3.5 is attacked
    /// (and answers back) even with no monster around
    #[test]
    fn attack_selects_a_nearby_player_too() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c); // me = 7 at (0, 0)
        c.players.push(CPlayer {
            id: 8, name: "foebot".into(), cls: 0, zone: 0, level: 1, x: 1.0, y: 0.0,
            hp: 1.0, maxhp: 1.0, mp: 1.0, maxmp: 1.0, gold: 0, xp: 0, facing: 0.0,
            dead: false, bot: true, gm: false, combo: false, target: 0, max_ench: 0,
            mount: 0, running: false, anim: 0,
            ab_cd: [0.0; 3], party: 0,
        });
        c.lmb_edge = true;
        c.update(0.016);
        let f = frames(&c);
        assert!(
            f.iter().any(|(id, p)| *id == M_ATTACK && p.starts_with(&8u32.to_le_bytes())),
            "{f:?}"
        );
    }

    /// the attack pick skips party-mates: a party wall is not a target — with
    /// only a party-mate in reach the pick sends target 0 (the server then
    /// falls back to its own monster search)
    #[test]
    fn attack_pick_skips_party_mates() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c); // me = 7 at (0, 0)
        c.players.push(CPlayer {
            id: 8, name: "matebot".into(), cls: 0, zone: 0, level: 1, x: 1.0, y: 0.0,
            hp: 1.0, maxhp: 1.0, mp: 1.0, maxmp: 1.0, gold: 0, xp: 0, facing: 0.0,
            dead: false, bot: true, gm: false, combo: false, target: 0, max_ench: 0,
            mount: 0, running: false, anim: 0,
            ab_cd: [0.0; 3], party: 8,
        });
        c.players[0].party = 8; // me joins the party anchored at 8
        c.lmb_edge = true;
        c.update(0.016);
        let f = frames(&c);
        assert!(
            f.iter().any(|(id, p)| *id == M_ATTACK && p.starts_with(&0u32.to_le_bytes())),
            "{f:?}"
        );
    }

    /// the humanoid flag rides the monster flags byte (bit 3): the client
    /// draws enemy NPCs as humanoids with the red bar + name label.
    #[test]
    fn ent_upd_decodes_the_humanoid_flag() {
        let mut c = Client::default();
        let mut w = W::new();
        w.u32(0); // players count
        w.u32(1); // monsters count
        w.u32(9); // monster id
        w.strf("foe_marauder", 24);
        w.u32(0); // zone
        w.f32(10.0); // x
        w.f32(12.0); // y
        w.u16(48); // hp
        w.u16(48); // maxhp
        w.u8(3); // level
        w.u8(8); // size * 10
        w.u8(8); // flags: humanoid (bit 3)
        w.u32(0); // target
        w.u32(0); // projectiles count
        w.u32(0); // ground items count
        w.u32(0); // buildings count
        w.u8(0); // bags unchanged
        c.apply_ent_upd(&w.b);
        assert!(c.monsters[0].humanoid);
        assert!(!c.monsters[0].boss);
        assert!(!c.monsters[0].enraged);
        assert!(!c.monsters[0].ranged);
    }

    /// RMB next to a kill pile opens the loot panel: a bot corpse's pile sits
    /// at its feet, so right-clicking the corpse must surface the list.
    #[test]
    fn rmb_near_a_kill_pile_opens_the_loot_panel() {
        let mut c = Client::default();
        rider(&mut c);
        c.scene = Scene::World;
        c.panel = 0;
        c.bags.push(CBag { id: 50, zone: 0, x: 1.0, y: 0.0, kind: 0, items: vec![] });
        c.rmb_edge = true;
        c.update(1.0 / 60.0);
        assert_eq!(c.panel, 10, "RMB next to the pile must open the loot panel");
    }

    /// RMB next to an open party loot roll opens the loot panel too — a party
    /// kill turns the pile into roll windows instead of a bag, so the pile is
    /// reachable from the rolls alone. The roll system still decides who takes
    /// the item; the panel shows it (no TAKE) until everyone PASSes it to ground.
    #[test]
    fn rmb_near_a_party_roll_opens_the_loot_panel() {
        let mut c = Client::default();
        rider(&mut c);
        c.scene = Scene::World;
        c.panel = 0;
        c.open_rolls.push(OpenRoll { id: 1, name: "sword".into(), slot: 0, rarity: 0, deadline: c.t + 15.0, x: 1.0, y: 0.0 });
        c.rmb_edge = true;
        c.update(1.0 / 60.0);
        assert_eq!(c.panel, 10, "RMB next to the party roll must open the loot panel");
    }

    /// RMB next to a ground drop opens the loot panel too: a party roll that
    /// everyone PASSed resolves to the ground, so right-clicking the pile must
    /// surface the list — the same LIST the mobile LOOT button opens.
    #[test]
    fn rmb_near_a_ground_drop_opens_the_loot_panel() {
        let mut c = Client::default();
        rider(&mut c);
        c.scene = Scene::World;
        c.panel = 0;
        c.ground.push(CGround {
            zone: 0,
            x: 1.0,
            y: 0.0,
            item: CItem { key: "wood".into(), name: "Wood".into(), ..Default::default() },
        });
        c.rmb_edge = true;
        c.update(1.0 / 60.0);
        assert_eq!(c.panel, 10, "RMB next to the ground drop must open the loot panel");
    }

    /// the panel only opens within its own sweep radius: a drop 5 tiles away
    /// must leave RMB alone (the walk-over pickup still covers it).
    #[test]
    fn rmb_far_from_a_ground_drop_keeps_the_panel_closed() {
        let mut c = Client::default();
        rider(&mut c);
        c.scene = Scene::World;
        c.panel = 0;
        c.ground.push(CGround {
            zone: 0,
            x: 5.0,
            y: 0.0,
            item: CItem { key: "wood".into(), name: "Wood".into(), ..Default::default() },
        });
        c.rmb_edge = true;
        c.update(1.0 / 60.0);
        assert_eq!(c.panel, 0, "a far drop must not open the loot panel");
    }

    /// a dirty M_ENT_UPD bag section repopulates the client's bag list — a
    /// fresh kill pile must reach the client without a zone change.
    #[test]
    fn ent_upd_dirty_bags_repopulate() {
        let mut c = Client::default();
        let mut w = W::new();
        w.u32(0); // players
        w.u32(0); // monsters
        w.u32(0); // projectiles
        w.u32(0); // ground items
        w.u32(0); // buildings
        w.u8(1); // bags dirty
        w.u32(1); // one bag
        w.u32(50); // id
        w.u32(0); // zone
        w.f32(1.0); // x
        w.f32(0.0); // y
        w.u8(0); // kind: kill pile
        w.u16(1); // one item
        lf_net::encode_item(&lf_rpg::item("wood"), &mut w);
        c.apply_ent_upd(&w.b);
        assert_eq!(c.bags.len(), 1);
        assert_eq!(c.bags[0].id, 50);
        assert_eq!(c.bags[0].items.len(), 1);
    }

    #[test]
    fn chat_and_social_senders_carry_their_payloads() {
        let mut c = Client::default();
        c.send_chat_msg(0, "", "hello");
        c.send_chat_msg(4, "bob", "psst");
        c.send_friend_add(7);
        c.send_friend_del("bob");
        c.send_block_add(9);
        c.send_block_del("cat");
        let f = frames(&c);
        assert_eq!(f.len(), 6);
        // general chat: chan byte + text
        assert_eq!(f[0].0, M_CHAT);
        assert_eq!(f[0].1[0], 0);
        assert_eq!(&f[0].1[1..], b"hello");
        // private: chan 4, target strf(24), then text
        assert_eq!(f[1].0, M_CHAT);
        assert_eq!(f[1].1[0], 4);
        let mut want = Vec::new();
        want.extend_from_slice(b"bob");
        want.resize(24, 0);
        assert_eq!(&f[1].1[1..25], &want[..]);
        assert_eq!(&f[1].1[25..], b"psst");
        // friend add: u32 pid
        assert_eq!(f[2].0, M_FRIEND_ADD);
        assert_eq!(&f[2].1[..], &7u32.to_le_bytes()[..]);
        // friend del: strf(24) account
        assert_eq!(f[3].0, M_FRIEND_DEL);
        assert_eq!(&f[3].1[0..3], b"bob");
        assert_eq!(&f[3].1[3..24], &[0u8; 21]);
        // block add: u32 pid
        assert_eq!(f[4].0, M_BLOCK_ADD);
        assert_eq!(&f[4].1[..], &9u32.to_le_bytes()[..]);
        // block del: strf(24) account
        assert_eq!(f[5].0, M_BLOCK_DEL);
        assert_eq!(&f[5].1[0..3], b"cat");
    }

    #[test]
    fn friend_add_name_carries_the_character_name() {
        let mut c = Client::default();
        c.send_friend_add_name("bobchar");
        let f = frames(&c);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].0, M_FRIEND_ADD_NAME);
        // strf(32): the name, then zero padding
        assert_eq!(&f[0].1[0..7], b"bobchar");
        assert_eq!(&f[0].1[7..32], &[0u8; 25]);
    }

    #[test]
    fn social_state_frame_populates_friends_and_blocks() {
        let mut c = Client::default();
        let mut w = W::new();
        w.u16(2);
        w.strf("bob", 24);
        w.u8(1);
        w.strf("bobby", 32);
        w.strf("cat", 24);
        w.u8(0);
        w.strf("", 32);
        w.u16(1);
        w.strf("dog", 24);
        w.strf("", 32);
        c.apply(M_SOCIAL_STATE, &w.b);
        assert_eq!(c.friends.len(), 2);
        assert_eq!(c.friends[0].account, "bob");
        assert!(c.friends[0].online);
        assert_eq!(c.friends[0].char_name, "bobby");
        assert!(!c.friends[1].online);
        assert_eq!(c.blocks.len(), 1);
        assert_eq!(c.blocks[0].account, "dog");
    }

    #[test]
    fn chat_events_tag_their_channel() {
        let mut c = Client::default();
        c.me = 1;
        c.players.push(CPlayer {
            id: 2, name: "bob".into(), cls: 0, zone: 0, level: 1, x: 0.0, y: 0.0,
            hp: 1.0, maxhp: 1.0, mp: 1.0, maxmp: 1.0, gold: 0, xp: 0, facing: 0.0,
            dead: false, bot: false, gm: false, combo: false, target: 0, max_ench: 0,
            mount: 0, running: false, anim: 0,
            ab_cd: [0.0; 3], party: 0,
        });
        // general chat shows the sender's name
        c.apply_event(&SimEvent::Chat { from: 2, text: "hi".into(), chan: 0, target: String::new() });
        let l = c.chat_lines.last().unwrap();
        assert_eq!(l.chan, 0);
        assert!(l.text.contains("[bob] hi"), "{}", l.text);
        // a stored PM (from = 0) falls back to its target as the sender name
        c.apply_event(&SimEvent::Chat { from: 0, text: "yo".into(), chan: 4, target: "bob".into() });
        let l = c.chat_lines.last().unwrap();
        assert_eq!(l.chan, 4);
        assert!(l.text.contains("[PM] bob: yo"), "{}", l.text);
    }
}
