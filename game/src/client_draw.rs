//! ============================================================================
//! LUMENFORGE ENGINE — lf-game::client_draw
//! Shared renderer: world view, KO-style glows, HUD, minimap, panels.
//! Deterministic + std-only: used by desktop (Win32) and web (WASM) targets.
//! ============================================================================

use lf_core::{DrawList, Font, ImageStore, rgba, mix};
use lf_world::{
    B_ARENA, B_COURT, B_DESERT, B_FOREST, B_GRASS, B_INNER, B_PLAZA, B_ROAD, B_SNOW, B_STONE, B_SWAMP, B_WATER,
    D_BUSH, D_CACTUS, D_CAMPFIRE, D_CASTLE_TOWER, D_CASTLE_WALL, D_DOOR, D_FLOWER, D_FENCE, D_FLAGPOLE, D_NONE,
    D_PILLAR, D_REED, D_ROCK, D_ROOF_A, D_ROOF_B, D_ROOF_C, D_SAVECRYSTAL, D_SIGN, D_SNOWBUSH, D_TENT, D_TREE1, D_TREE2, D_WALL_A, D_WELL,
    N_GEM, N_HERB, N_IRON, N_SLIME, N_STONE, N_WOOD,
};
use lf_rpg::{abilities, xp_to_next, BUILDS, RECIPES, SHOP_STOCK, QUESTS, can_craft, monster, mount_def};
use lf_rpg::Recipe;

use super::client::{ChatLine, CFriend, CBlock, Client, CItem, CPlayer, Scene, TILE, rarity_color, OpenRoll, CPartyRow};

// ---------------------------------------------------------------------------
// Per-frame input snapshot (targets fill this; ASCII letters/digits pass through)
// ---------------------------------------------------------------------------
pub const K_UP: u32 = 200;
pub const K_DOWN: u32 = 201;
pub const K_LEFT: u32 = 202;
pub const K_RIGHT: u32 = 203;
pub const K_F9: u32 = 204;
pub const K_ESCAPE: u32 = 27;

pub struct Inp {
    pub keys: [bool; 256],
    pub keys_prev: [bool; 256],
    /// key-down events latched by the target since the previous frame
    /// (catches fast keydown/keyup pairs that both arrive between frames)
    pub edges: [bool; 256],
    pub mouse_x: i32,
    pub mouse_y: i32,
    pub lmb: bool,
    pub rmb: bool,
    pub lmb_edge: bool,
    pub rmb_edge: bool,
    /// printable chars received this frame (name/chat entry)
    pub chars: Vec<char>,
    pub backspace: bool,
    /// active touch contacts in logical 960x600 canvas coords — one per finger
    /// down. Targets report these (browser pointer events / WM_TOUCH); the
    /// touch widgets hit-test them. Empty for mouse/keyboard players, so the
    /// touch layer never draws for them.
    pub touches: Vec<Touch>,
}

/// One active touch contact. `id` is the browser pointerId / Windows touch id,
/// stable while the finger stays down. `down` latches true when the finger
/// lands and the target clears it after each frame: button hit tests fire per
/// contact, so a stick finger can keep holding while another finger taps
/// RUN/RIDE/ATK at the same time.
#[derive(Clone)]
pub struct Touch {
    pub id: u32,
    pub x: i32,
    pub y: i32,
    pub down: bool,
}
impl Inp {
    pub fn down(&self, k: u32) -> bool {
        (k as usize) < 256 && self.keys[k as usize]
    }
    pub fn edge(&self, k: u32) -> bool {
        (k as usize) < 256
            && (self.edges[k as usize] || (self.keys[k as usize] && !self.keys_prev[k as usize]))
    }
}

const CLS_NAMES: [&str; 3] = ["WARRIOR", "MAGE", "ARCHER"];
/// Five-class names (creation chips + selection cards).
const CLS_NAMES5: [&str; 5] = ["WARRIOR", "MAGE", "ROGUE", "CLERIC", "RANGER"];
/// Five-race names (creation chips).
const RACE_NAMES5: [&str; 5] = ["HUMAN", "ELF", "DWARF", "ORC", "HALFLING"];
fn cls_color(c: u32) -> u32 {
    match c {
        0 => rgba(190, 70, 60, 255),
        1 => rgba(80, 110, 210, 255),
        2 => rgba(90, 170, 80, 255),
        3 => rgba(200, 160, 60, 255),
        4 => rgba(80, 180, 180, 255),
        _ => rgba(90, 170, 80, 255),
    }
}
fn biome_color(b: u8) -> u32 {
    match b {
        B_GRASS => rgba(56, 112, 58, 255),
        B_FOREST => rgba(38, 86, 50, 255),
        B_DESERT => rgba(198, 178, 116, 255),
        B_SNOW => rgba(206, 214, 226, 255),
        B_SWAMP => rgba(70, 86, 56, 255),
        B_WATER => rgba(34, 62, 128, 255),
        B_ROAD => rgba(148, 130, 98, 255),
        B_PLAZA => rgba(166, 158, 148, 255),
        B_COURT => rgba(148, 140, 128, 255),
        B_STONE => rgba(72, 72, 82, 255),
        B_ARENA => rgba(104, 50, 46, 255),
        B_INNER => rgba(96, 84, 70, 255),
        _ => rgba(80, 80, 80, 255),
    }
}
fn deco_color(d: u8) -> u32 {
    match d {
        D_TREE1 => rgba(30, 70, 34, 255),
        D_TREE2 => rgba(40, 84, 40, 255),
        D_ROCK => rgba(110, 110, 118, 255),
        D_CACTUS => rgba(70, 130, 70, 255),
        D_SNOWBUSH => rgba(150, 190, 210, 255),
        D_REED => rgba(90, 130, 80, 255),
        D_FLOWER => rgba(220, 140, 190, 255),
        D_BUSH => rgba(46, 100, 52, 255),
        D_FENCE => rgba(140, 110, 70, 255),
        D_ROOF_A => rgba(150, 60, 50, 255),
        D_ROOF_B => rgba(70, 90, 150, 255),
        D_ROOF_C => rgba(130, 100, 60, 255),
        D_WALL_A => rgba(90, 84, 78, 255),
        D_DOOR => rgba(60, 44, 30, 255),
        D_CASTLE_WALL => rgba(100, 96, 100, 255),
        D_CASTLE_TOWER => rgba(84, 80, 88, 255),
        D_WELL => rgba(90, 92, 100, 255),
        D_SIGN => rgba(150, 120, 80, 255),
        D_CAMPFIRE => rgba(200, 120, 40, 255),
        D_SAVECRYSTAL => rgba(90, 220, 230, 255),
        D_PILLAR => rgba(120, 116, 124, 255),
        D_TENT => rgba(140, 120, 90, 255),
        _ => rgba(0, 0, 0, 0),
    }
}
fn node_color(ty: u8) -> u32 {
    match ty {
        N_WOOD => rgba(150, 110, 60, 255),
        N_STONE => rgba(130, 130, 138, 255),
        N_IRON => rgba(200, 120, 90, 255),
        N_HERB => rgba(110, 200, 110, 255),
        N_SLIME => rgba(120, 220, 160, 255),
        N_GEM => rgba(190, 120, 230, 255),
        _ => rgba(200, 200, 200, 255),
    }
}

// ---------------------------------------------------------------------------
// Main per-frame entry
// ---------------------------------------------------------------------------
/// Advance + render one frame. `dt` in seconds.
pub fn draw_frame(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    // Touch widgets fold into the normal input path: the virtual stick adds a
    // movement vector, the USE button raises the interact edge. Classified
    // before handle_input so both land in the same per-frame input writes.
    let ts = touch_state(c, inp);
    handle_input(c, inp, vw, vh, &ts);
    c.update(1.0 / 60.0);

    // EXIT GAME (options menu): the targets stop the app — desktop leaves the
    // message loop, the web glue closes the socket + window. The in-canvas
    // exit screen keeps the frame alive until the tab/window actually closes.
    if c.quit {
        d.rect(0, 0, vw, vh, rgba(10, 12, 22, 255));
        d.textc(vw / 2, vh / 2 - 24, "GAME EXITED", 2, rgba(230, 232, 250, 255));
        d.textc(vw / 2, vh / 2 + 6, "the game has been closed", 1, rgba(150, 155, 185, 255));
        d.textc(vw / 2, vh / 2 + 26, "close this window (or tab) to finish", 1, rgba(120, 120, 150, 255));
        return;
    }
    if !c.kicked.is_empty() {
        kick_screen(c, inp, vw, vh, d);
        return;
    }
    // UI scenes are drawn by the shared renderer: desktop blits every scene,
    // the web clears the DIB and lets the DOM screens draw over it.
    match c.scene {
        Scene::Login => login(c, inp, vw, vh, d),
        Scene::Title => title(c, inp, vw, vh, d),
        Scene::Selection => selection_screen(c, inp, vw, vh, d),
        Scene::Creation => creation_screen(c, inp, vw, vh, d),
        Scene::World => {
            world(c, inp, vw, vh, d);
            hud(c, inp, vw, vh, d);
            panel(c, inp, vw, vh, d);
            loot_roll_window(c, inp, vw, vh, d);
            party_notices(c, vw, d);
            if c.options_menu {
                options_menu(c, inp, vw, vh, d);
            }
        }
    }
    // touch widgets draw last, on top of every scene (stick, action buttons,
    // virtual keyboard)
    if c.touch_on {
        touch_widgets(c, inp, vw, vh, d);
    }
}

fn handle_input(c: &mut Client, inp: &Inp, _vw: i32, _vh: i32, ts: &TState) {
    // chat entry (panel 4)
    if c.panel == 4 {
        for ch in &inp.chars {
            if ch.is_ascii_graphic() && c.chat_buf.len() < 80 {
                c.chat_buf.push(*ch);
            }
        }
        if inp.backspace {
            c.chat_buf.pop();
        }
        if inp.edge(13) {
            let msg = c.chat_buf.clone();
            c.chat_buf.clear();
            if !msg.is_empty() {
                let target = c.chat_target.clone();
                c.send_chat_msg(c.chat_chan, &target, &msg);
            }
            c.panel = 0;
        }
        if inp.edge(K_ESCAPE) {
            c.chat_buf.clear();
            c.panel = 0;
        }
        return;
    }
    // friends panel (panel 12, friends view): the add-friend field owns the
    // keyboard — typed characters go to social_buf, ENTER sends the name
    // (M_FRIEND_ADD_NAME), Escape closes the panel
    if c.panel == 12 && c.social_view == 0 {
        for ch in &inp.chars {
            if ch.is_ascii_graphic() && c.social_buf.len() < 25 {
                c.social_buf.push(*ch);
            }
        }
        if inp.backspace {
            c.social_buf.pop();
        }
        if inp.edge(13) {
            let name = c.social_buf.trim().to_string();
            c.social_buf.clear();
            if !name.is_empty() {
                c.send_friend_add_name(&name);
            }
        }
        if inp.edge(K_ESCAPE) {
            c.social_buf.clear();
            c.panel = 0;
        }
        return;
    }
    // UI scenes: text entry into the active screen's field. The selection
    // screen has no text field (cards + buttons only).
    match c.scene {
        Scene::Title => {
            for ch in &inp.chars {
                if (*ch == '-' || ch.is_ascii_alphanumeric()) && c.char_name.len() < 25 {
                    c.char_name.push(*ch);
                }
            }
            if inp.backspace {
                c.char_name.pop();
            }
            return;
        }
        Scene::Creation => {
            let mut edited = false;
            for ch in &inp.chars {
                if ch.is_ascii_graphic() && c.creation_name_input.len() < 25 {
                    c.creation_name_input.push(*ch);
                    edited = true;
                }
            }
            if inp.backspace {
                c.creation_name_input.pop();
                edited = true;
            }
            if edited {
                c.creation_err.clear();
            }
            return;
        }
        Scene::Selection => return,
        Scene::World => {}
        Scene::Login => {
            // account form entry: chars go to the focused field
            for ch in &inp.chars {
                if *ch == '\t' {
                    c.auth_field = match c.auth_field {
                        0 => 1,
                        1 => if c.login_mode == 1 { 2 } else { 0 },
                        _ => 0,
                    };
                } else {
                    let max = if c.auth_field == 0 { 20 } else { 32 };
                    let ok = if c.auth_field == 0 {
                        ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_'
                    } else {
                        ch.is_ascii_graphic()
                    };
                    if ok {
                        match c.auth_field {
                            0 => { if c.account_name.len() < max { c.account_name.push(*ch); } }
                            1 => { if c.account_pass.len() < max { c.account_pass.push(*ch); } }
                            _ => { if c.account_confirm.len() < max { c.account_confirm.push(*ch); } }
                        }
                    }
                }
            }
            if inp.backspace {
                match c.auth_field {
                    0 => { c.account_name.pop(); }
                    1 => { c.account_pass.pop(); }
                    _ => { c.account_confirm.pop(); }
                }
            }
            if inp.edge(9) {
                c.auth_field = match c.auth_field {
                    0 => 1,
                    1 => if c.login_mode == 1 { 2 } else { 0 },
                    _ => 0,
                };
            }
            if inp.edge(13) {
                c.submit_login();
            }
            return;
        }
    }
    // options menu open (Escape): the modal freezes movement + hotkeys —
    // Escape closes it, the menu's buttons handle the rest
    if c.options_menu {
        c.move_dir = (0.0, 0.0);
        if inp.edge(K_ESCAPE) {
            c.options_menu = false;
        }
        return;
    }
    // movement
    let mut dx = 0.0f32;
    let mut dy = 0.0f32;
    if inp.down(119) || inp.down(87) || inp.down(K_UP) {
        dy -= 1.0;
    }
    if inp.down(115) || inp.down(83) || inp.down(K_DOWN) {
        dy += 1.0;
    }
    if inp.down(97) || inp.down(65) || inp.down(K_LEFT) {
        dx -= 1.0;
    }
    if inp.down(100) || inp.down(68) || inp.down(K_RIGHT) {
        dx += 1.0;
    }
    if c.panel == 0 && c.me != 0 {
        // virtual stick adds onto WASD/arrows; both clamp to [-1, 1]
        c.move_dir = ((dx + ts.stick.0).clamp(-1.0, 1.0), (dy + ts.stick.1).clamp(-1.0, 1.0));
    } else {
        c.move_dir = (0.0, 0.0);
    }
    // facing toward mouse (world px)
    if let Some(mp) = c.my() {
        let wx = inp.mouse_x as f32 + c.cam_x as f32 - _vw as f32 / 2.0;
        let wy = inp.mouse_y as f32 + c.cam_y as f32 - _vh as f32 / 2.0;
        let px = mp.x * TILE as f32;
        let py = mp.y * TILE as f32;
        if (wx - px).abs() > 4.0 || (wy - py).abs() > 4.0 {
            c.facing = (wy - py).atan2(wx - px);
        }
    }
    c.mouse_x = inp.mouse_x;
    c.mouse_y = inp.mouse_y;
    c.lmb = inp.lmb;
    c.rmb = inp.rmb;
    // attack edge: the mouse click, or an ATK button contact tap — the stick
    // finger holds lmb, so a second finger's ATK tap never latches the mouse
    // edge; update() consumes this once per frame
    c.lmb_edge = inp.lmb_edge || ts.atk_btn;
    // USE button on the touch overlay raises the interact edge
    c.rmb_edge = inp.rmb_edge || ts.use_btn;
    // hotkeys
    if inp.edge(105) {
        c.panel = if c.panel == 1 { 0 } else { 1 };
    } else if inp.edge(113) {
        c.panel = if c.panel == 2 { 0 } else { 2 };
    } else if inp.edge(99) {
        c.panel = if c.panel == 3 { 0 } else { 3 };
    } else if inp.edge(116) {
        c.panel = if c.panel == 4 { 0 } else { 4 };
        if c.panel == 4 {
            c.chat_buf.clear();
        }
    } else if inp.edge(103) {
        if is_gm(c) {
            c.panel = if c.panel == 5 { 0 } else { 5 };
        }
    } else if inp.edge(104) {
        c.panel = if c.panel == 6 { 0 } else { 6 };
    } else if inp.edge(121) {
        c.panel = if c.panel == 7 { 0 } else { 7 };
    } else if inp.edge(98) {
        c.panel = if c.panel == 9 { 0 } else { 9 };
    } else if inp.edge(112) {
        c.panel = if c.panel == 11 { 0 } else { 11 };
    } else if inp.edge(111) {
        // O: friends / blocks panel (the touch FRIENDS button mirrors this)
        c.panel = if c.panel == 12 { 0 } else { 12 };
    } else if inp.edge(K_F9) {
        if is_gm(c) {
            c.panel = if c.panel == 8 { 0 } else { 8 };
        }
    } else if inp.edge(114) {
        // quick-use first consumable
        if let Some(i) = c.inv.iter().position(|it| it.kind == 1) {
            c.send_item_use(i as u8);
        }
    } else if (inp.edge(49) || inp.edge(50) || inp.edge(51)) && c.panel == 0 {
        let slot = if inp.edge(49) { 0 } else if inp.edge(50) { 1 } else { 2 };
        c.send_ability(slot);
    } else if inp.edge(K_ESCAPE) {
        // a panel open: Escape just closes it; otherwise it opens the options
        // menu (the menu toggles closed via the early gate above)
        if c.panel != 0 {
            c.panel = 0;
            c.sel = -1;
        } else {
            c.options_menu = true;
        }
    } else if inp.edge(102) {
        // F: save at camp/chest
        if near_build(c, 4) || near_build(c, 0) {
            c.send_save_req();
        }
    } else if inp.edge(109) {
        // M: ride / dismount cycle (the touch RIDE button mirrors this)
        c.toggle_mount();
    } else if inp.edge(16) {
        // Shift: run toggle (the touch RUN button mirrors this)
        c.toggle_run();
    } else if inp.edge(108) {
        // L: sweep the ground drops + treasure bags around the player (the
        // touch LOOT button opens the loot LIST instead; this stays the direct
        // sweep for keyboard players)
        c.send_loot();
    }
    // ability bar cells (bottom-centre): the click/tap path for the 1/2/3
    // hotkeys — a contact tap (touch screen) or a mouse click edge fires the
    // ability. Lives here, not in touch_widgets, so it works on BOTH targets
    // with or without touch_on: desktop mouse users get clickable cells, and
    // the touch path keeps firing through the same tap_hit. Gated like the
    // hotkeys (no panel; the options menu's early-return above freezes it
    // too); the server owns the cd/mp/dead checks, so a tap during cooldown is
    // a harmless no-op just like 1/2/3.
    if c.panel == 0 && !c.options_menu {
        for i in 0..3u8 {
            let (x, y, w, h) = ability_cell(_vw, _vh, i);
            if tap_hit(inp, x, y, w, h) {
                c.send_ability(i);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Touch widgets — mobile browsers + Windows touch monitors
// ---------------------------------------------------------------------------
// Targets report active touch contacts in logical 960x600 canvas space (browser
// pointer events / WM_TOUCH). The first contact flips `touch_on` and the widget
// layer appears: a virtual stick (bottom-left thumb rest), an ATK cluster
// (attack / interact / menu / keyboard), and an on-screen keyboard for name and
// chat entry. Everything folds into the existing input path — the stick vector
// into c.move_dir, USE into the interact edge, keyboard keys into the scene's
// text field — so mouse/keyboard players never see any of it.

struct TState {
    /// virtual stick vector (-1..1 per axis): deadzoned at the raw thumb,
    /// then eased frame-to-frame inside touch_state
    stick: (f32, f32),
    /// USE button was tapped this frame (the click that started on it)
    use_btn: bool,
    /// ATK button contact tap this frame: raises the attack edge. The stick
    /// finger holds lmb, so a second finger's ATK tap never latches the mouse
    /// edge — update() consumes c.lmb_edge once per frame.
    atk_btn: bool,
}

// stick zone: bottom-left thumb rest, above the status bars
const STICK_CX: i32 = 100;
const STICK_CY: i32 = 452;
const STICK_R: i32 = 62;
// stick feel: fraction of the radius inside which thumb tremor is ignored,
// plus the per-frame easing factors (the renderer steps a fixed 1/60 s, so
// frame-constant factors behave identically on both targets). The movement
// vector eases toward the raw thumb target (~100 ms to settle) so direction
// changes, deadzone crossings and releases glide; the knob trails a touch
// faster so it stays glued to the finger.
const STICK_DEAD: f32 = 0.25;
const STICK_EASE: f32 = 0.32;
const KNOB_EASE: f32 = 0.45;
// action buttons: ATK big, USE/MENU/ABC ring around it
const BTN_ATK: (i32, i32, i32) = (850, 440, 36);
const BTN_USE: (i32, i32, i32) = (926, 506, 27);
const BTN_MENU: (i32, i32, i32) = (850, 530, 27);
const BTN_ABC: (i32, i32, i32) = (776, 506, 27);
// mount / run toggles + loot + party (World scene only): RIDE above ATK, RUN
// left of it, LOOT above RUN, PARTY right of RIDE
const BTN_RIDE: (i32, i32, i32) = (850, 372, 27);
const BTN_RUN: (i32, i32, i32) = (776, 440, 27);
const BTN_LOOT: (i32, i32, i32) = (776, 372, 27);
const BTN_PARTY: (i32, i32, i32) = (926, 372, 27);
// friends/blocks panel toggle (World scene only): the touch path for O
const BTN_FRNDS: (i32, i32, i32) = (776, 304, 27);
// options-menu entry (World scene only): the touch path for Escape — phones
// have no keyboard, so OPT opens/closes the menu (Escape is keyboard-only)
const BTN_OPT: (i32, i32, i32) = (926, 440, 27);

// virtual-keyboard letter rows, upper + lower (the CAPS key picks one)
const KB_DIGITS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
const KB_ROW2U: [&str; 10] = ["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"];
const KB_ROW2L: [&str; 10] = ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"];
const KB_ROW3U: [&str; 9] = ["A", "S", "D", "F", "G", "H", "J", "K", "L"];
const KB_ROW3L: [&str; 9] = ["a", "s", "d", "f", "g", "h", "j", "k", "l"];
const KB_ROW4U: [&str; 7] = ["Z", "X", "C", "V", "B", "N", "M"];
const KB_ROW4L: [&str; 7] = ["z", "x", "c", "v", "b", "n", "m"];

fn in_circ(x: i32, y: i32, cx: i32, cy: i32, r: i32) -> bool {
    let dx = x - cx;
    let dy = y - cy;
    dx * dx + dy * dy <= r * r
}

fn in_rect(x: i32, y: i32, rx: i32, ry: i32, rw: i32, rh: i32) -> bool {
    x >= rx && x < rx + rw && y >= ry && y < ry + rh
}

/// A button tap this frame: a contact that just went down inside the rect
/// (per-finger — a stick finger can hold while another taps), OR the mouse
/// click edge over it. Both paths landing on the same button still fire once.
fn tap_hit(inp: &Inp, x: i32, y: i32, w: i32, h: i32) -> bool {
    inp.touches.iter().any(|t| t.down && in_rect(t.x, t.y, x, y, w, h))
        || (inp.lmb_edge && in_rect(inp.mouse_x, inp.mouse_y, x, y, w, h))
}

/// Circular version of tap_hit for the round action buttons.
fn tap_hit_c(inp: &Inp, cx: i32, cy: i32, r: i32) -> bool {
    inp.touches.iter().any(|t| t.down && in_circ(t.x, t.y, cx, cy, r))
        || (inp.lmb_edge && in_circ(inp.mouse_x, inp.mouse_y, cx, cy, r))
}

/// Geometry of one ability-bar cell (bottom-centre, World scene): the three
/// cells carry the class abilities and are the click/tap path for the 1/2/3
/// hotkeys. Shared by hud() (draw + hot state) and handle_input() (tap
/// handling) so both hit the exact same rect.
fn ability_cell(vw: i32, vh: i32, i: u8) -> (i32, i32, i32, i32) {
    let ax = vw / 2 - 3 * 40 / 2;
    (ax + i as i32 * 40, vh - 34, 36, 28)
}

/// Classify the current contacts: virtual-stick vector + USE tap. Runs before
/// handle_input so the stick folds into movement and USE into the interact
/// edge; MENU/ABC/keyboard are applied in touch_widgets (after the scenes, like
/// every other in-canvas button).
fn touch_state(c: &mut Client, inp: &Inp) -> TState {
    if !inp.touches.is_empty() {
        c.touch_on = true;
    }

    // ---- floating stick ----
    // The stick anchors where the thumb first went down instead of at the zone
    // center: the vector is measured from that anchor, so the thumb can start
    // anywhere in the zone and drag a full-range stick in any direction. While
    // anchored, a finger that slides past the rim keeps its direction at full
    // magnitude instead of dropping the stick, and the anchor only clears when
    // the contact actually lifts — after which the vector eases to zero and the
    // character glides to a stop instead of snapping.
    let mut anchor = match c.stick_anchor {
        Some(a) if inp.touches.iter().any(|t| t.id == a.0) => Some(a), // still down
        _ => None, // finger lifted (or no anchor yet): look for a new one below
    };
    if anchor.is_none() {
        // promote the first contact resting in the zone (a thumb landing on the
        // rim, or a finger that slid in from outside); same-frame handoff when
        // the anchored finger lifts
        match inp
            .touches
            .iter()
            .find(|t| in_circ(t.x, t.y, STICK_CX, STICK_CY, STICK_R))
        {
            Some(t) => {
                let a = (t.id, t.x, t.y);
                c.stick_anchor = Some(a);
                anchor = Some(a);
            }
            None => c.stick_anchor = None,
        }
    }

    // Raw target from the anchor: deadzoned, rim-clamped, direction preserved
    // when the finger drags past the rim. The knob tracks the raw finger
    // offset (anchor offset + finger offset, clamped to the rim), expressed
    // from the zone center for the widget draw.
    let mut target = (0.0f32, 0.0f32);
    let mut knob = (0.0f32, 0.0f32);
    if let Some((id, ax, ay)) = anchor {
        if let Some(t) = inp.touches.iter().find(|t| t.id == id) {
            let dx = (t.x - ax) as f32;
            let dy = (t.y - ay) as f32;
            let m = (dx * dx + dy * dy).sqrt() / STICK_R as f32;
            if m > STICK_DEAD {
                let k = m.min(1.0) / m;
                target = (dx / STICK_R as f32 * k, dy / STICK_R as f32 * k);
            }
            let kk = if m > 1.0 { 1.0 / m } else { 1.0 };
            knob = (
                (ax - STICK_CX) as f32 + dx * kk,
                (ay - STICK_CY) as f32 + dy * kk,
            );
        }
    }

    // Ease the movement vector and the knob toward their targets so direction
    // changes and releases glide instead of snapping.
    c.stick_vec = (
        c.stick_vec.0 + (target.0 - c.stick_vec.0) * STICK_EASE,
        c.stick_vec.1 + (target.1 - c.stick_vec.1) * STICK_EASE,
    );
    c.stick_knob = (
        c.stick_knob.0 + (knob.0 - c.stick_knob.0) * KNOB_EASE,
        c.stick_knob.1 + (knob.1 - c.stick_knob.1) * KNOB_EASE,
    );

    // USE / ATK: per-finger contact taps — a stick finger can keep holding
    // (lmb stays latched) while another finger taps a button, so each button
    // hit-tests the contacts that just went down; the mouse edge path covers
    // mouse/pen players (the click that started on the button).
    let use_btn = tap_hit_c(inp, BTN_USE.0, BTN_USE.1, BTN_USE.2);
    let atk_btn = tap_hit_c(inp, BTN_ATK.0, BTN_ATK.1, BTN_ATK.2);
    TState { stick: c.stick_vec, use_btn, atk_btn }
}

/// Draw the touch layer and handle its buttons. Keyboard keys push characters
/// into whichever text field the scene owns (creation name / chat buffer).
fn touch_widgets(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    // ---- virtual stick zone ----
    d.circle(STICK_CX, STICK_CY, STICK_R as f32, rgba(12, 14, 24, 110));
    d.ring(STICK_CX, STICK_CY, STICK_R as f32, 2, rgba(110, 115, 160, 200));
    // knob eases toward the stick contact (touch_state keeps the offset), so
    // it glides between contacts and settles back to the center on release
    let knob = (
        STICK_CX + c.stick_knob.0.round() as i32,
        STICK_CY + c.stick_knob.1.round() as i32,
    );
    d.circle(knob.0, knob.1, 16.0, rgba(70, 76, 110, 220));
    d.ring(knob.0, knob.1, 16.0, 2, rgba(150, 160, 220, 200));
    // pivot marker: where the stick finger first went down (floating stick)
    if let Some((_, ax, ay)) = c.stick_anchor {
        d.ring(ax, ay, 21.0, 1, rgba(150, 160, 220, 70));
    }

    // ---- action buttons ----
    let atk_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_ATK.0, BTN_ATK.1, BTN_ATK.2));
    let use_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_USE.0, BTN_USE.1, BTN_USE.2));
    let menu_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_MENU.0, BTN_MENU.1, BTN_MENU.2));
    let abc_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_ABC.0, BTN_ABC.1, BTN_ABC.2));
    d.circle(BTN_ATK.0, BTN_ATK.1, BTN_ATK.2 as f32, rgba(20, 22, 36, if atk_hot { 235 } else { 200 }));
    d.ring(
        BTN_ATK.0, BTN_ATK.1, BTN_ATK.2 as f32, 2,
        if atk_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
    );
    d.textc(BTN_ATK.0, BTN_ATK.1 - 4, "ATK", 1, rgba(230, 232, 250, 255));
    d.circle(BTN_USE.0, BTN_USE.1, BTN_USE.2 as f32, rgba(20, 22, 36, if use_hot { 235 } else { 200 }));
    d.ring(
        BTN_USE.0, BTN_USE.1, BTN_USE.2 as f32, 2,
        if use_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
    );
    d.textc(BTN_USE.0, BTN_USE.1 - 4, "USE", 1, rgba(230, 232, 250, 255));
    d.circle(BTN_MENU.0, BTN_MENU.1, BTN_MENU.2 as f32, rgba(20, 22, 36, if menu_hot { 235 } else { 200 }));
    d.ring(
        BTN_MENU.0, BTN_MENU.1, BTN_MENU.2 as f32, 2,
        if menu_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
    );
    d.textc(BTN_MENU.0, BTN_MENU.1 - 4, "MENU", 1, rgba(230, 232, 250, 255));
    d.circle(BTN_ABC.0, BTN_ABC.1, BTN_ABC.2 as f32, rgba(20, 22, 36, if abc_hot { 235 } else { 200 }));
    d.ring(
        BTN_ABC.0, BTN_ABC.1, BTN_ABC.2 as f32, 2,
        if abc_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
    );
    d.textc(BTN_ABC.0, BTN_ABC.1 - 4, "ABC", 1, rgba(230, 232, 250, 255));

    // ---- mount / run toggles + loot (world scene only) ----
    if c.scene == Scene::World {
        let riding = c.my().map(|p| p.mount != 0).unwrap_or(false);
        let running = c.my().map(|p| p.running).unwrap_or(false);
        let ride_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_RIDE.0, BTN_RIDE.1, BTN_RIDE.2));
        let run_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_RUN.0, BTN_RUN.1, BTN_RUN.2));
        let loot_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_LOOT.0, BTN_LOOT.1, BTN_LOOT.2));
        // LOOT announces itself: gold ring while a drop sits within the sweep
        // radius the sim uses (2.5 tiles — 6.25 = 2.5 squared)
        let loot_ready = c
            .my()
            .map(|mp| {
                c.ground.iter().any(|g| {
                    g.zone == c.zone
                        && ((g.x - mp.x) * (g.x - mp.x) + (g.y - mp.y) * (g.y - mp.y)) <= 6.25
                }) || c.bags.iter().any(|b| {
                    b.zone == c.zone
                        && ((b.x - mp.x) * (b.x - mp.x) + (b.y - mp.y) * (b.y - mp.y)) <= 6.25
                })
            })
            .unwrap_or(false);
        d.circle(BTN_RIDE.0, BTN_RIDE.1, BTN_RIDE.2 as f32, rgba(20, 22, 36, if ride_hot { 235 } else { 200 }));
        d.ring(
            BTN_RIDE.0, BTN_RIDE.1, BTN_RIDE.2 as f32, 2,
            if riding { rgba(230, 190, 80, 255) } else if ride_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
        );
        d.textc(BTN_RIDE.0, BTN_RIDE.1 - 4, "RIDE", 1, rgba(230, 232, 250, 255));
        d.circle(BTN_RUN.0, BTN_RUN.1, BTN_RUN.2 as f32, rgba(20, 22, 36, if run_hot { 235 } else { 200 }));
        d.ring(
            BTN_RUN.0, BTN_RUN.1, BTN_RUN.2 as f32, 2,
            if running { rgba(120, 220, 140, 255) } else if run_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
        );
        d.textc(BTN_RUN.0, BTN_RUN.1 - 4, "RUN", 1, rgba(230, 232, 250, 255));
        d.circle(BTN_LOOT.0, BTN_LOOT.1, BTN_LOOT.2 as f32, rgba(20, 22, 36, if loot_hot { 235 } else { 200 }));
        d.ring(
            BTN_LOOT.0, BTN_LOOT.1, BTN_LOOT.2 as f32, 2,
            // gold while a drop sits in the sweep radius OR the list is open
            // (the button is the list's toggle now)
            if loot_ready || c.panel == 10 { rgba(230, 190, 80, 255) } else if loot_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
        );
        d.textc(BTN_LOOT.0, BTN_LOOT.1 - 4, "LOOT", 1, rgba(230, 232, 250, 255));
        // OPT: the options-menu entry (the touch path for Escape)
        let opt_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_OPT.0, BTN_OPT.1, BTN_OPT.2));
        d.circle(BTN_OPT.0, BTN_OPT.1, BTN_OPT.2 as f32, rgba(20, 22, 36, if opt_hot { 235 } else { 200 }));
        d.ring(
            BTN_OPT.0, BTN_OPT.1, BTN_OPT.2 as f32, 2,
            // gold while the menu is open (the button is the menu's toggle)
            if c.options_menu { rgba(230, 190, 80, 255) } else if opt_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
        );
        d.textc(BTN_OPT.0, BTN_OPT.1 - 4, "OPT", 1, rgba(230, 232, 250, 255));
        // PARTY: the party-panel toggle (the touch path for P)
        let party_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_PARTY.0, BTN_PARTY.1, BTN_PARTY.2));
        d.circle(BTN_PARTY.0, BTN_PARTY.1, BTN_PARTY.2 as f32, rgba(20, 22, 36, if party_hot { 235 } else { 200 }));
        d.ring(
            BTN_PARTY.0, BTN_PARTY.1, BTN_PARTY.2 as f32, 2,
            // gold while the party panel is open (the button is the panel's toggle)
            if c.panel == 11 { rgba(230, 190, 80, 255) } else if party_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
        );
        d.textc(BTN_PARTY.0, BTN_PARTY.1 - 4, "PARTY", 1, rgba(230, 232, 250, 255));
        // FRIENDS: the friends/blocks panel toggle (the touch path for O)
        let frnds_hot = inp.touches.iter().any(|t| in_circ(t.x, t.y, BTN_FRNDS.0, BTN_FRNDS.1, BTN_FRNDS.2));
        d.circle(BTN_FRNDS.0, BTN_FRNDS.1, BTN_FRNDS.2 as f32, rgba(20, 22, 36, if frnds_hot { 235 } else { 200 }));
        d.ring(
            BTN_FRNDS.0, BTN_FRNDS.1, BTN_FRNDS.2 as f32, 2,
            // gold while the social panel is open (the button is the panel's toggle)
            if c.panel == 12 { rgba(230, 190, 80, 255) } else if frnds_hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
        );
        d.textc(BTN_FRNDS.0, BTN_FRNDS.1 - 4, "FRIENDS", 1, rgba(230, 232, 250, 255));
    }

    // ---- button actions ----
    // Independent checks, not a chain: each finger's contact fires its own
    // button (two thumbs can press two buttons in one frame), and the mouse
    // edge still fires for mouse/pen players.
    if tap_hit_c(inp, BTN_MENU.0, BTN_MENU.1, BTN_MENU.2) {
        if c.options_menu {
            // the options menu covers the panel cycle: MENU closes it
            c.options_menu = false;
        } else {
            // cycle panels: inv -> quest -> craft -> shop -> chat -> friends -> close
            c.panel = match c.panel {
                0 => 1,
                1 => 2,
                2 => 3,
                3 => 6,
                6 => 4,
                4 => 12,
                12 => 0,
                _ => 0,
            };
            if c.panel == 4 {
                c.kb_open = true;
            }
        }
    }
    if tap_hit_c(inp, BTN_ABC.0, BTN_ABC.1, BTN_ABC.2) {
        c.kb_open = !c.kb_open;
    }
    if c.scene == Scene::World && tap_hit_c(inp, BTN_RIDE.0, BTN_RIDE.1, BTN_RIDE.2) {
        c.toggle_mount();
    }
    if c.scene == Scene::World && tap_hit_c(inp, BTN_RUN.0, BTN_RUN.1, BTN_RUN.2) {
        c.toggle_run();
    }
    if c.scene == Scene::World && tap_hit_c(inp, BTN_LOOT.0, BTN_LOOT.1, BTN_LOOT.2) {
        // The touch LOOT button opens the loot LIST (panel 10) instead of
        // sweeping everything with the old direct send_loot: tap a row's TAKE
        // to loot that pile, TAKE ALL for the sweep, tap LOOT again to close.
        // The L hotkey keeps the direct sweep for keyboard players.
        c.panel = if c.panel == 10 { 0 } else { 10 };
    }
    if c.scene == Scene::World && tap_hit_c(inp, BTN_OPT.0, BTN_OPT.1, BTN_OPT.2) {
        // OPT toggles the options menu — the touch path for Escape
        c.options_menu = !c.options_menu;
    }
    if c.scene == Scene::World && tap_hit_c(inp, BTN_PARTY.0, BTN_PARTY.1, BTN_PARTY.2) {
        // PARTY toggles the party panel — the touch path for P
        c.panel = if c.panel == 11 { 0 } else { 11 };
    }
    if c.scene == Scene::World && tap_hit_c(inp, BTN_FRNDS.0, BTN_FRNDS.1, BTN_FRNDS.2) {
        // FRIENDS toggles the friends/blocks panel — the touch path for O
        c.panel = if c.panel == 12 { 0 } else { 12 };
    }

    // ---- virtual keyboard (name / chat entry) ----
    // open triggers: ABC button, tapping the creation name field, tapping the
    // chat input box, tapping a login field
    if c.scene == Scene::Creation && tap_hit(inp, 90, 50, 300, 22) {
        c.kb_open = true;
    }
    if c.scene == Scene::Login {
        if tap_hit(inp, 330, 264, 300, 22)
            || tap_hit(inp, 330, 302, 300, 22)
            || (c.login_mode == 1 && tap_hit(inp, 330, 344, 300, 22))
        {
            c.kb_open = true;
        }
    }
    if c.panel == 4 && tap_hit(inp, vw / 2 - 208, vh / 2 + 106, 336, 22) {
        c.kb_open = true;
    }
    // the friends panel's add-friend field (the box sits 44 px below the top
    // of the 372-tall centred panel)
    if c.panel == 12 && c.social_view == 0 && tap_hit(inp, vw / 2 - 188, vh / 2 - 142, 300, 22) {
        c.kb_open = true;
    }
    if c.kb_open {
        let kw = 400;
        let kx = (vw - kw) / 2;
        let ky = vh - 190;
        d.rect(kx, ky, kw, 178, rgba(14, 16, 28, 245));
        d.recto(kx, ky, kw, 178, 1, rgba(100, 106, 155, 255));
        // letter rows flip case with the CAPS key; ?123 swaps them for the
        // symbols page so case-sensitive passwords and special chars can be
        // typed without a physical keyboard
        let rows: Vec<Vec<(&str, i32)>> = if c.kb_sym {
            vec![
                vec![("!", 28), ("@", 28), ("#", 28), ("$", 28), ("%", 28), ("^", 28), ("&", 28), ("*", 28), ("-", 28), ("_", 28)],
                vec![("+", 28), ("=", 28), ("(", 28), (")", 28), ("[", 28), ("]", 28), ("{", 28), ("}", 28), ("|", 28), ("\\", 28)],
                vec![(":", 28), (";", 28), ("\"", 28), ("'", 28), ("<", 28), (">", 28), (",", 28), (".", 28), ("?", 28), ("`", 28)],
                vec![("ABC", 44), ("SPC", 44), ("DEL", 56), ("OK", 44)],
            ]
        } else {
            let (r2, r3, r4) = if c.kb_caps { (KB_ROW2U, KB_ROW3U, KB_ROW4U) } else { (KB_ROW2L, KB_ROW3L, KB_ROW4L) };
            let mut row3: Vec<(&str, i32)> = vec![("CAPS", 44)];
            row3.extend(r3.iter().map(|s| (*s, 28)));
            row3.push(("DEL", 56));
            let mut row4: Vec<(&str, i32)> = vec![("?123", 44)];
            row4.extend(r4.iter().map(|s| (*s, 28)));
            row4.push(("SPC", 56));
            row4.push(("OK", 44));
            vec![
                KB_DIGITS.iter().map(|s| (*s, 28)).collect(),
                r2.iter().map(|s| (*s, 28)).collect(),
                row3,
                row4,
            ]
        };
        let mut y = ky + 10;
        for row in rows.iter() {
            let w: i32 = row.iter().map(|(_, w)| *w + 3).sum::<i32>() - 3;
            let mut x = kx + (kw - w) / 2;
            for (label, wkey) in row.iter() {
                // SEND replaces OK while the chat panel owns the keyboard, ADD
                // while the friends panel's add-friend field is up
                let ok: &str = if *label == "OK" && c.panel == 4 {
                    "SEND"
                } else if *label == "OK" && c.panel == 12 {
                    "ADD"
                } else {
                    *label
                };
                if tap_hit(inp, x, y, *wkey, 30) {
                    if *label == "DEL" {
                        kb_back(c);
                    } else if *label == "SPC" {
                        kb_push(c, ' ');
                    } else if *label == "OK" {
                        if c.panel == 4 {
                            let msg = c.chat_buf.clone();
                            let target = c.chat_target.clone();
                            c.send_chat_msg(c.chat_chan, &target, &msg);
                            c.chat_buf.clear();
                            c.panel = 0;
                        } else if c.panel == 12 {
                            // friend add: send the typed name — the panel stays
                            // open so the refreshed list shows the new friend
                            let name = c.social_buf.trim().to_string();
                            c.social_buf.clear();
                            if !name.is_empty() {
                                c.send_friend_add_name(&name);
                            }
                        }
                        c.kb_open = false;
                    } else if *label == "CAPS" {
                        // sticky: stays until tapped again
                        c.kb_caps = !c.kb_caps;
                    } else if *label == "?123" {
                        c.kb_sym = true;
                    } else if *label == "ABC" {
                        c.kb_sym = false;
                    } else {
                        let b = label.as_bytes();
                        if b.len() == 1 {
                            kb_push(c, b[0] as char);
                        }
                    }
                }
                let hot = inp.touches.iter().any(|t| in_rect(t.x, t.y, x, y, *wkey, 30));
                // CAPS stays lit while the toggle is on
                let lit = *label == "CAPS" && c.kb_caps;
                d.rect(x, y, *wkey, 30, rgba(30, 32, 52, if hot { 255 } else { 230 }));
                d.recto(
                    x, y, *wkey, 30, 1,
                    if hot || lit { rgba(150, 160, 220, 255) } else { rgba(95, 100, 145, 255) },
                );
                d.textc(x + *wkey / 2, y + 11, ok, 1, rgba(230, 232, 250, 255));
                x += *wkey + 3;
            }
            y += 30 + 6;
        }
    }
}

/// Keyboard char -> the scene's text field (creation name / chat buffer /
/// title name / the friends panel's add-friend field). Mirrors handle_input's
/// entry filters (the title name takes '-' or alphanumerics, the login
/// username likewise plus '_'), so the keyboard's own keys can't slip an
/// invalid char into a validated field.
fn kb_push(c: &mut Client, ch: char) {
    match c.scene {
        // The 25-char cap lives inside the arm: a guarded arm used to fall
        // through to the chat buffer below once the name hit the cap.
        Scene::Creation => {
            if c.creation_name_input.len() < 25 {
                c.creation_name_input.push(ch);
            }
            c.creation_err.clear();
        }
        Scene::Title => {
            if (ch == '-' || ch.is_ascii_alphanumeric()) && c.char_name.len() < 25 {
                c.char_name.push(ch);
            }
        }
        Scene::Login => match c.auth_field {
            0 => {
                if (ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') && c.account_name.len() < 20 {
                    c.account_name.push(ch);
                }
            }
            1 => { if c.account_pass.len() < 32 { c.account_pass.push(ch); } }
            _ => { if c.account_confirm.len() < 32 { c.account_confirm.push(ch); } }
        },
        _ => {
            // the world scene's text fields: the friends panel's add-friend
            // entry while it's open, the chat buffer otherwise
            if c.panel == 12 {
                if c.social_buf.len() < 25 {
                    c.social_buf.push(ch);
                }
            } else if c.chat_buf.len() < 80 {
                c.chat_buf.push(ch);
            }
        }
    }
}
fn kb_back(c: &mut Client) {
    match c.scene {
        Scene::Creation => {
            c.creation_name_input.pop();
            c.creation_err.clear();
        }
        Scene::Title => {
            c.char_name.pop();
        }
        Scene::Login => match c.auth_field {
            0 => {
                c.account_name.pop();
            }
            1 => {
                c.account_pass.pop();
            }
            _ => {
                c.account_confirm.pop();
            }
        },
        _ => {
            if c.panel == 12 {
                c.social_buf.pop();
            } else {
                c.chat_buf.pop();
            }
        }
    };
}

fn is_gm(c: &Client) -> bool {
    c.my().map(|p| p.gm).unwrap_or(false) || c.name.to_lowercase().starts_with("gm_")
}
fn near_build(c: &Client, kind: u8) -> bool {
    let mp = match c.my() {
        Some(p) => p,
        None => return false,
    };
    c.buildings.iter().any(|b| {
        b.kind == kind
            && (b.x as f32 - mp.x).abs() < 3.0
            && (b.y as f32 - mp.y).abs() < 3.0
    })
}

// ---------------------------------------------------------------------------
// Title screen
// ---------------------------------------------------------------------------
fn title(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    // Boot/connecting screen. The list request goes out when the socket opens
    // (target-side); M_CREA_LIST lands on the selection scene client-side.
    // ENTER / click re-requests the list (useful when the server is slow).
    if inp.edge(13) || inp.lmb_edge {
        c.send_select_chars();
    }
    // Self-heal: while the socket is open but we're still parked here (the
    // list reply was lost in flight, or the user backed out to the title),
    // re-request the saved-character list every 2 s so the hub screen always
    // comes back without a click.
    if c.connected && (c.t % 2.0) < (1.0 / 60.0) as f32 {
        c.send_select_chars();
    }

    d.rect(0, 0, vw, vh, rgba(10, 12, 22, 255));
    d.glow(vw / 2, vh / 3, 260.0, rgba(90, 70, 160, 255), 0.35);
    d.glow(vw / 2, vh / 3, 120.0, rgba(140, 120, 220, 255), 0.25);
    d.textc(vw / 2, vh / 3 - 60, "A E T H E R I A", 4, rgba(225, 220, 255, 255));
    d.textc(vw / 2, vh / 3 + 4, "an online action-RPG engine — 20 Hz authoritative server", 1, rgba(140, 140, 170, 255));

    let st = if c.tx.is_empty() && !c.connected {
        "connecting to wss://backend-aetheria.plancksoft.net/ ..."
    } else {
        "loading characters ..."
    };
    d.textc(vw / 2, vh / 3 + 28, st, 1, rgba(255, 200, 90, 255));
    d.textc(vw / 2, vh - 44, "I=inv  Q=quests  C=craft  H=shop  T=chat  O=friends  G=gm  F9=editor  R=potion  L=loot  1/2/3=skills", 1, rgba(120, 120, 150, 255));
}

// ---------------------------------------------------------------------------
// Login screen (the account gate: sign in / register, then selection)
// ---------------------------------------------------------------------------
fn login(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    // ---- background ----
    d.rect(0, 0, vw, vh, rgba(10, 12, 22, 255));
    d.glow(vw / 2, vh / 3, 260.0, rgba(90, 70, 160, 255), 0.35);
    d.glow(vw / 2, vh / 3, 120.0, rgba(140, 120, 220, 255), 0.25);
    d.textc(vw / 2, vh / 3 - 110, "A E T H E R I A", 4, rgba(225, 220, 255, 255));
    let heading = if c.login_mode == 1 { "CREATE ACCOUNT" } else { "SIGN IN" };
    d.textc(vw / 2, vh / 3 - 52, heading, 1, rgba(140, 140, 170, 255));

    // ---- mode tabs ----
    let t_in = btn(c, inp, vw / 2 - 160, 216, 150, 26, "SIGN IN", d);
    let t_up = btn(c, inp, vw / 2 + 10, 216, 150, 26, "REGISTER", d);
    if t_in { c.login_mode = 0; c.auth_msg.clear(); }
    if t_up { c.login_mode = 1; c.auth_msg.clear(); }
    // active tab underline
    d.rect(vw / 2 - 160, 244, 150, 2, if c.login_mode == 0 { rgba(150, 160, 255, 255) } else { rgba(60, 64, 96, 255) });
    d.rect(vw / 2 + 10, 244, 150, 2, if c.login_mode == 1 { rgba(150, 160, 255, 255) } else { rgba(60, 64, 96, 255) });

    // ---- fields ----
    // username
    d.text(252, 268, "username", 1, rgba(200, 200, 220, 255));
    d.rect(330, 264, 300, 22, rgba(24, 26, 40, 255));
    d.recto(330, 264, 300, 22, 1, if c.auth_field == 0 { rgba(150, 160, 255, 255) } else { rgba(90, 95, 130, 255) });
    d.text(336, 268, &c.account_name, 1, rgba(235, 235, 250, 255));
    // password (masked)
    d.text(252, 310, "password", 1, rgba(200, 200, 220, 255));
    d.rect(330, 302, 300, 22, rgba(24, 26, 40, 255));
    d.recto(330, 302, 300, 22, 1, if c.auth_field == 1 { rgba(150, 160, 255, 255) } else { rgba(90, 95, 130, 255) });
    let masked: String = std::iter::repeat('*').take(c.account_pass.len()).collect();
    d.text(336, 306, &masked, 1, rgba(235, 235, 250, 255));
    // confirm (register only, masked)
    if c.login_mode == 1 {
        d.text(252, 352, "confirm", 1, rgba(200, 200, 220, 255));
        d.rect(330, 344, 300, 22, rgba(24, 26, 40, 255));
        d.recto(330, 344, 300, 22, 1, if c.auth_field == 2 { rgba(150, 160, 255, 255) } else { rgba(90, 95, 130, 255) });
        let masked2: String = std::iter::repeat('*').take(c.account_confirm.len()).collect();
        d.text(336, 348, &masked2, 1, rgba(235, 235, 250, 255));
    }

    // click a field to focus it
    if inp.lmb_edge {
        if in_rect(inp.mouse_x, inp.mouse_y, 330, 264, 300, 22) { c.auth_field = 0; }
        if in_rect(inp.mouse_x, inp.mouse_y, 330, 302, 300, 22) { c.auth_field = 1; }
        if c.login_mode == 1 && in_rect(inp.mouse_x, inp.mouse_y, 330, 344, 300, 22) { c.auth_field = 2; }
    }

    // ---- submit ----
    let label = if c.login_mode == 1 { "REGISTER" } else { "SIGN IN" };
    let b_submit = btn(c, inp, vw / 2 - 150, 396, 300, 30, label, d);
    if b_submit { c.submit_login(); }

    // ---- message + hint ----
    if !c.auth_msg.is_empty() {
        d.textc(vw / 2, 448, &c.auth_msg, 1, rgba(255, 160, 90, 255));
    }
    d.textc(vw / 2, 560, "TAB switches fields · ENTER submits · REGISTER creates a new account", 1, rgba(120, 120, 150, 255));
}

// ---------------------------------------------------------------------------
// Character selection screen (the hub: pick / create / delete a saved char)
// ---------------------------------------------------------------------------
fn selection_screen(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let per = (c.selection_chars_per_page as usize).max(1);
    let count = c.selection_chars.len();
    let pages = ((count + per - 1) / per).max(1);
    let page = (c.selection_page as usize % pages).min(pages - 1);
    let start = page * per;

    // ---- keyboard ----
    if inp.edge(K_LEFT) {
        c.selection_page = ((page + pages - 1) % pages) as u32;
    }
    if inp.edge(K_RIGHT) {
        c.selection_page = ((page + 1) % pages) as u32;
    }
    if inp.edge(13) {
        c.confirm_selection();
    }

    // ---- background + header ----
    d.rect(0, 0, vw, vh, rgba(10, 12, 22, 255));
    d.glow(vw / 2, vh / 3, 260.0, rgba(90, 70, 160, 255), 0.35);
    d.text(30, 14, "CHARACTER SELECTION", 1, rgba(225, 220, 255, 255));
    if !c.signed_in_as.is_empty() {
        d.text(240, 14, &format!("account: {}", c.signed_in_as), 1, rgba(150, 160, 220, 255));
    }
    let pi = format!("page {} / {}", page + 1, pages);
    d.text(790, 14, &pi, 1, rgba(140, 140, 170, 255));

    // ---- buttons row (fn btn draws + returns clicked) ----
    let b_new = btn(c, inp, 30, 44, 90, 28, "NEW", d);
    let b_del = btn(c, inp, 130, 44, 100, 28, "DELETE", d);
    let b_prev = btn(c, inp, 240, 44, 84, 28, "< PREV", d);
    let b_next = btn(c, inp, 334, 44, 84, 28, "NEXT >", d);
    let b_back = btn(c, inp, 428, 44, 84, 28, "LOG OUT", d);
    let b_enter = btn(c, inp, 700, 44, 230, 28, "ENTER WORLD", d);

    // ---- cards: 4 per row, 2 rows ----
    let n = per.min(count.saturating_sub(start));
    for k in 0..n {
        let row = k / 4;
        let col = k % 4;
        let x = 24 + col as i32 * 224;
        let y = 96 + row as i32 * 200;
        let sel = c.selection_sel as usize == start + k;
        d.rect(x, y, 216, 192, rgba(24, 26, 40, 255));
        d.recto(x, y, 216, 192, if sel { 2 } else { 1 }, if sel { rgba(150, 160, 255, 255) } else { rgba(90, 95, 130, 255) });
        let cd = &c.selection_chars[start + k];
        d.textc(x + 108, y + 20, &cd.name, 1, rgba(235, 235, 250, 255));
        d.textc(x + 108, y + 52, CLS_NAMES5[(cd.cls as usize) % 5], 1, cls_color(cd.cls));
        d.textc(x + 108, y + 74, &format!("Level {}{}", cd.level, if cd.gm { "  GM" } else { "" }), 1, rgba(150, 150, 175, 255));
        // click a card to pick it
        if inp.lmb_edge {
            let (mx, my) = (inp.mouse_x, inp.mouse_y);
            if mx >= x && mx < x + 216 && my >= y && my < y + 192 {
                c.selection_sel = (start + k) as u32;
            }
        }
    }
    if count == 0 {
        d.textc(vw / 2, 250, "no characters saved yet", 1, rgba(140, 140, 170, 255));
        d.textc(vw / 2, 274, "click NEW to create one", 1, rgba(140, 140, 170, 255));
    }

    // ---- apply button actions ----
    if b_new { c.go_to_creation(); }
    if b_del { c.delete_selected_char(); }
    if b_prev { c.selection_page = ((page + pages - 1) % pages) as u32; }
    if b_next { c.selection_page = ((page + 1) % pages) as u32; }
    if b_back { c.log_out(); }
    if b_enter { c.confirm_selection(); }

    d.textc(vw / 2, 560, "click a card to select · ENTER to enter the world · NEW to create · DELETE to remove · LOG OUT to sign out", 1, rgba(120, 120, 150, 255));
}

// ---------------------------------------------------------------------------
// Creation-screen sliders (level + the seven stats)
// ---------------------------------------------------------------------------
const SLIDER_X: i32 = 90;
const SLIDER_W: i32 = 560;
const SLIDER_KNOB_W: i32 = 14;

/// Track rect (x, y, w, h) for a creation slider: slot 0 = level,
/// slots 2..=8 = the seven stats (STR..LCK).
fn slider_rect(slot: u8) -> (i32, i32, i32, i32) {
    if slot == 0 {
        (SLIDER_X, 206, SLIDER_W, 16)
    } else {
        let row = slot as i32 - 2;
        (SLIDER_X, 272 + row * 30 + 4, SLIDER_W, 16)
    }
}

fn draw_slider(d: &mut DrawList, value: u16, slot: u8, dragging: bool) {
    let (tx, ty, tw, th) = slider_rect(slot);
    // track
    d.rect(tx, ty, tw, th, rgba(24, 26, 40, 255));
    d.recto(tx, ty, tw, th, 1, rgba(90, 95, 130, 255));
    // fill from the left edge up to the knob centre
    let frac = value.saturating_sub(1) as f32 / 98.0;
    let knob_x = tx + (frac * (tw - SLIDER_KNOB_W) as f32) as i32;
    let fill_w = knob_x + SLIDER_KNOB_W / 2 - tx;
    if fill_w > 0 {
        d.rect(tx, ty, fill_w, th, rgba(50, 54, 90, 255));
    }
    // knob (24 px tall, centred on the track)
    let ky = ty + th / 2 - 12;
    d.rect(knob_x, ky, SLIDER_KNOB_W, 24, if dragging { rgba(150, 160, 255, 255) } else { rgba(90, 95, 130, 255) });
    d.recto(knob_x, ky, SLIDER_KNOB_W, 24, 1, rgba(150, 160, 255, 255));
}

// ---------------------------------------------------------------------------
// Character creation screen (canvas version of the web creation form)
// ---------------------------------------------------------------------------
fn creation_screen(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    // ---- input ----
    // name entry is handled by handle_input (chars -> creation_name_input)
    if inp.edge(13) {
        c.confirm_creation();
    }
    let mut arr = [c.creation_stats.0, c.creation_stats.1, c.creation_stats.2, c.creation_stats.3, c.creation_stats.4, c.creation_stats.5, c.creation_stats.6, c.creation_stats.7, c.creation_stats.8];
    // Sliders: level (slot 0) + the seven stats (slots 2..8). Drag state lives
    // on the client so a drag survives the frames where the cursor leaves the
    // track; LMB held updates the value, release ends the drag.
    if let Some(slot) = c.slider_drag {
        if inp.lmb {
            let (tx, _, tw, _) = slider_rect(slot);
            let frac = ((inp.mouse_x - tx) as f32 / (tw - SLIDER_KNOB_W) as f32).clamp(0.0, 1.0);
            arr[slot as usize] = (1 + (frac * 98.0).round() as u32) as u16;
        } else {
            c.slider_drag = None;
        }
    }
    if inp.lmb_edge {
        let (mx, my) = (inp.mouse_x, inp.mouse_y);
        // class chips (5)
        for i in 0..5 {
            let x = 90 + i * 160;
            if mx >= x && mx < x + 150 && my >= 92 && my < 122 {
                c.creation_cls = i as u32;
                c.creation_cls_ui = i as u32;
            }
        }
        // race chips (5)
        for i in 0..5 {
            let x = 90 + i * 160;
            if mx >= x && mx < x + 150 && my >= 146 && my < 176 {
                c.creation_race = i as u32;
            }
        }
        // GM [No] / [Yes]
        if mx >= 90 && mx < 160 && my >= 236 && my < 264 {
            arr[1] = 0;
        } else if mx >= 170 && mx < 240 && my >= 236 && my < 264 {
            arr[1] = 1;
        }
        // slider tracks: a press starts a drag and jumps the value to the
        // pressed position (slot 0 = level, 2..8 = the seven stats)
        for slot in [0u8, 2, 3, 4, 5, 6, 7, 8] {
            let (tx, ty, tw, th) = slider_rect(slot);
            if mx >= tx && mx < tx + tw && my >= ty - 4 && my < ty + th + 4 {
                c.slider_drag = Some(slot);
                let frac = ((mx - tx) as f32 / (tw - SLIDER_KNOB_W) as f32).clamp(0.0, 1.0);
                arr[slot as usize] = (1 + (frac * 98.0).round() as u32) as u16;
                break;
            }
        }
    }
    c.creation_stats = (arr[0], arr[1], arr[2], arr[3], arr[4], arr[5], arr[6], arr[7], arr[8]);

    // ---- background ----
    d.rect(0, 0, vw, vh, rgba(10, 12, 22, 255));
    d.glow(vw / 2, vh / 3, 260.0, rgba(90, 70, 160, 255), 0.35);
    d.text(30, 14, "CREATE CHARACTER", 1, rgba(225, 220, 255, 255));

    // name
    d.text(30, 52, "name", 1, rgba(200, 200, 220, 255));
    d.rect(90, 50, 300, 22, rgba(24, 26, 40, 255));
    d.recto(90, 50, 300, 22, 1, rgba(90, 95, 130, 255));
    d.text(96, 54, &c.creation_name_input, 1, rgba(235, 235, 250, 255));
    if !c.creation_err.is_empty() {
        d.text(400, 54, &c.creation_err, 1, rgba(255, 160, 90, 255));
    }

    // class chips (5)
    d.text(30, 96, "class", 1, rgba(200, 200, 220, 255));
    for i in 0..5 {
        let x = 90 + i * 160;
        let sel = c.creation_cls == i as u32;
        d.rect(x, 92, 150, 30, if sel { rgba(50, 54, 90, 255) } else { rgba(24, 26, 40, 255) });
        d.recto(x, 92, 150, 30, 1, if sel { rgba(150, 160, 255, 255) } else { rgba(90, 95, 130, 255) });
        d.textc(x + 75, 98, CLS_NAMES5[i as usize], 1, cls_color(i as u32));
    }

    // race chips (5)
    d.text(30, 150, "race", 1, rgba(200, 200, 220, 255));
    for i in 0..5 {
        let x = 90 + i * 160;
        let sel = c.creation_race == i as u32;
        d.rect(x, 146, 150, 30, if sel { rgba(50, 54, 90, 255) } else { rgba(24, 26, 40, 255) });
        d.recto(x, 146, 150, 30, 1, if sel { rgba(150, 160, 255, 255) } else { rgba(90, 95, 130, 255) });
        d.textc(x + 75, 152, RACE_NAMES5[i as usize], 1, rgba(200, 200, 220, 255));
    }

    // level slider (drag the knob; the value shows at the right)
    d.text(30, 204, "level", 1, rgba(200, 200, 220, 255));
    draw_slider(d, arr[0], 0, c.slider_drag == Some(0));
    d.text(660, 204, &format!("{}", arr[0]), 1, rgba(235, 235, 250, 255));

    // GM [No] / [Yes]
    d.text(30, 240, "gm", 1, rgba(200, 200, 220, 255));
    let no_sel = if arr[1] == 0 { rgba(50, 54, 90, 255) } else { rgba(24, 26, 40, 255) };
    let yes_sel = if arr[1] != 0 { rgba(50, 54, 90, 255) } else { rgba(24, 26, 40, 255) };
    d.rect(90, 236, 70, 28, no_sel);
    d.recto(90, 236, 70, 28, 1, rgba(90, 95, 130, 255));
    d.textc(125, 240, "No", 1, rgba(235, 235, 250, 255));
    d.rect(170, 236, 70, 28, yes_sel);
    d.recto(170, 236, 70, 28, 1, rgba(90, 95, 130, 255));
    d.textc(205, 240, "Yes", 1, rgba(235, 235, 250, 255));

    // stats rows: STR / DEX / CON / INT / AGI / VIT / LCK (slots 2..8)
    let stat_names = ["STR", "DEX", "CON", "INT", "AGI", "VIT", "LCK"];
    for row in 0..7usize {
        let y = 272 + row as i32 * 30;
        d.text(30, y + 4, stat_names[row], 1, rgba(200, 200, 220, 255));
        let slot = (row + 2) as u8;
        draw_slider(d, arr[row + 2], slot, c.slider_drag == Some(slot));
        d.text(660, y + 4, &format!("{}", arr[row + 2]), 1, rgba(235, 235, 250, 255));
    }

    // CANCEL / CREATE
    let b_cancel = btn(c, inp, 30, 530, 140, 34, "CANCEL", d);
    let b_create = btn(c, inp, 180, 530, 140, 34, "CREATE", d);
    if b_cancel { c.cancel_creation(); }
    if b_create { c.confirm_creation(); }

    d.textc(vw / 2, 580, "ENTER to create · CANCEL to go back · type a name, pick class/race, drag the sliders for level/stats", 1, rgba(120, 120, 150, 255));
}

fn kick_screen(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    // ENTER or click dismisses the screen. A session kick ("account signed in
    // from another session") returns to the login gate so the account can be
    // signed in again; every other kick returns to selection (the hub).
    let session_kick = c.kicked.contains("signed in from another session");
    if inp.edge(13) || inp.lmb_edge {
        c.kicked.clear();
        c.connected = false;
        if session_kick {
            c.go_to_login();
        } else {
            c.go_to_selection();
        }
        return;
    }
    d.rect(0, 0, vw, vh, rgba(20, 8, 10, 255));
    d.recto(vw / 2 - 160, vh / 2 - 40, 320, 80, 2, rgba(200, 60, 60, 255));
    d.textc(vw / 2, vh / 2 - 24, "DISCONNECTED", 2, rgba(255, 90, 90, 255));
    let msg = if c.kicked.len() > 56 {
        let s: String = c.kicked.chars().take(56).collect();
        s
    } else {
        c.kicked.clone()
    };
    d.textc(vw / 2, vh / 2 + 6, &msg, 1, rgba(230, 200, 200, 255));
    let hint = c.kicked.contains("rejoined");
    if hint {
        d.textc(vw / 2, vh / 2 + 46, "that name is in another session — join with a different name to play both at once", 1, rgba(180, 150, 150, 255));
        d.textc(vw / 2, vh / 2 + 64, "ENTER / click to return to character selection", 1, rgba(150, 120, 120, 255));
    } else if session_kick {
        d.textc(vw / 2, vh / 2 + 46, "another session signed in with your account — sign in again to take it back", 1, rgba(180, 150, 150, 255));
        d.textc(vw / 2, vh / 2 + 64, "ENTER / click to return to login", 1, rgba(150, 120, 120, 255));
    } else {
        d.textc(vw / 2, vh / 2 + 46, "ENTER / click to return to character selection", 1, rgba(150, 120, 120, 255));
    }
}

// ---------------------------------------------------------------------------
// World
// ---------------------------------------------------------------------------
fn world(c: &Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let shx = (c.t * 47.0).sin() * c.fx.shake;
    let shy = (c.t * 53.0).cos() * c.fx.shake;
    let ox = (c.cam_x - vw as f32 / 2.0) as i32 + shx as i32;
    let oy = (c.cam_y - vh as f32 / 2.0) as i32 + shy as i32;
    let px = |x: f32| (x * TILE as f32 - c.cam_x + vw as f32 / 2.0) as i32;
    let py = |y: f32| (y * TILE as f32 - c.cam_y + vh as f32 / 2.0) as i32;

    d.rect(0, 0, vw, vh, rgba(16, 18, 26, 255));
    if c.map_w == 0 {
        d.textc(vw / 2, vh / 2, "loading zone ...", 1, rgba(200, 200, 220, 255));
        draw_fx(c, vw, vh, d, px, py);
        return;
    }

    // tiles
    let x0 = (ox / TILE).max(0);
    let x1 = ((ox as f32 + vw as f32) / TILE as f32).min(c.map_w as f32 - 1.0) as i32;
    let y0 = (oy / TILE).max(0);
    let y1 = ((oy as f32 + vh as f32) / TILE as f32).min(c.map_h as f32 - 1.0) as i32;
    for ty in y0..=y1.max(y0) {
        for tx in x0..=x1.max(x0) {
            let i = (ty * c.map_w + tx) as usize;
            if i >= c.biome.len() {
                continue;
            }
            let sx = tx * TILE - ox;
            let sy = ty * TILE - oy;
            d.rect(sx, sy, TILE, TILE, biome_color(c.biome[i]));
            if c.solid[i] == 1 {
                d.rect(sx, sy, TILE, TILE, rgba(0, 0, 0, 110));
            }
            let dec = c.deco[i];
            if dec != D_NONE {
                let dc = deco_color(dec);
                match dec {
                    D_FLOWER => d.circle(sx + 8, sy + 8, 2.0, dc),
                    D_CAMPFIRE => {
                        d.circle(sx + 8, sy + 8, 3.0, dc);
                        d.glow(sx + 8, sy + 8, 26.0, rgba(255, 150, 50, 255), 0.22);
                    }
                    D_SAVECRYSTAL => {
                        d.recto(sx + 4, sy + 4, 8, 8, 1, dc);
                        let pulse = 0.20 + 0.10 * c.t.sin();
                        d.glow(sx + 8, sy + 8, 30.0, rgba(90, 220, 230, 255), pulse);
                    }
                    D_TREE1 | D_TREE2 => {
                        d.circle(sx + 8, sy + 6, 5.0, dc);
                        d.circle(sx + 6, sy + 9, 4.0, mix(dc, rgba(255, 255, 255, 255), 0.12));
                    }
                    D_ROCK => d.circle(sx + 8, sy + 9, 4.5, dc),
                    D_ROOF_A | D_ROOF_B | D_ROOF_C => d.rect(sx, sy, TILE, 6, dc),
                    D_WALL_A | D_CASTLE_WALL => d.rect(sx, sy, TILE, TILE, mix(dc, rgba(0, 0, 0, 255), 0.25)),
                    D_CASTLE_TOWER => {
                        d.rect(sx, sy, TILE, TILE, dc);
                        d.circle(sx + 8, sy + 8, 5.5, mix(dc, rgba(255, 255, 255, 255), 0.10));
                    }
                    D_FENCE => {
                        d.rect(sx, sy + 6, TILE, 2, dc);
                        d.rect(sx + 3, sy + 4, 2, 8, dc);
                        d.rect(sx + 11, sy + 4, 2, 8, dc);
                    }
                    D_PILLAR => d.circle(sx + 8, sy + 8, 5.0, dc),
                    _ => d.circle(sx + 8, sy + 9, 3.5, dc),
                }
            }
        }
    }

    // portals
    for (zx, zy, tgt) in &c.portals {
        let sx = zx * TILE - ox + TILE / 2;
        let sy = zy * TILE - oy + TILE / 2;
        let spin = (c.t * 1.5) % 6.283;
        d.ring(sx, sy, 7.0, 2, rgba(150, 120, 255, 255));
        d.glow(sx, sy, 16.0, rgba(140, 110, 255, 255), 0.28 + 0.10 * spin.sin());
        d.textc(sx, sy + 10, &format!("z{tgt}"), 1, rgba(200, 180, 255, 255));
    }

    // gathering nodes
    for n in &c.nodes {
        let sx = n.x * TILE - ox + TILE / 2;
        let sy = n.y * TILE - oy + TILE / 2;
        let c0 = node_color(n.ty);
        d.recto(sx - 5, sy - 5, 10, 10, 1, c0);
        d.circle(sx, sy, 3.0, c0);
        if n.uses == 0 {
            d.textc(sx, sy - 12, "empty", 1, rgba(180, 180, 180, 255));
        }
    }

    // buildings
    for b in &c.buildings {
        let sx = b.x * TILE - ox + TILE / 2;
        let sy = b.y * TILE - oy + TILE / 2;
        match b.kind {
            0 => {
                d.circle(sx, sy, 4.0, rgba(120, 90, 50, 255));
                d.circle(sx, sy, 2.5, rgba(255, 170, 60, 255));
                d.glow(sx, sy, 30.0, rgba(255, 150, 50, 255), 0.20 + 0.06 * c.t.sin());
            }
            1 => {
                d.circle(sx, sy, 2.5, rgba(255, 190, 80, 255));
                d.glow(sx, sy, 22.0, rgba(255, 170, 60, 255), 0.18);
            }
            2 => d.rect(sx - 7, sy - 3, 14, 6, rgba(150, 110, 60, 255)),
            3 => {
                d.line(sx, sy - 8, sx, sy + 8, 1, rgba(180, 180, 190, 255));
                d.rect(sx, sy - 8, 8, 5, rgba(200, 60, 60, 255));
            }
            4 => {
                d.rect(sx - 6, sy - 5, 12, 10, rgba(140, 100, 55, 255));
                d.recto(sx - 6, sy - 5, 12, 10, 1, rgba(210, 170, 90, 255));
            }
            5 => {
                d.rect(sx - 7, sy - 4, 14, 9, rgba(150, 120, 70, 255));
                d.rect(sx - 7, sy - 7, 14, 4, rgba(190, 70, 60, 255));
            }
            _ => d.circle(sx, sy, 4.0, rgba(150, 150, 150, 255)),
        }
    }

    // ground items (rarity glow)
    for g in &c.ground {
        if g.zone != c.zone {
            continue;
        }
        let sx = px(g.x);
        let sy = py(g.y);
        let rc = *rarity_color(&g.item.rarity);
        d.glow(sx, sy, 8.0 + g.item.rarity as f32 * 2.0, rc, 0.30);
        d.circle(sx, sy, 3.0, rc);
        d.circle(sx, sy - 1, 1.0, mix(rc, rgba(255, 255, 255, 255), 0.5));
    }

    // loot bags (kill piles + chests)
    for b in &c.bags {
        if b.zone != c.zone {
            continue;
        }
        let sx = px(b.x);
        let sy = py(b.y);
        match b.kind {
            0 => {
                // kill pile: a glowing heap of the dropped items
                d.glow(sx, sy, 11.0, rgba(255, 215, 90, 255), 0.28);
                d.circle(sx, sy, 4.0, rgba(200, 170, 80, 255));
                d.circle(sx - 3, sy - 2, 2.0, rgba(235, 205, 110, 255));
                d.circle(sx + 3, sy - 2, 2.0, rgba(235, 205, 110, 255));
                d.circle(sx, sy + 3, 2.0, rgba(235, 205, 110, 255));
            }
            1 => {
                // chest: brown box with gold trim + lock
                let pulse = 0.18 + 0.08 * c.t.sin();
                d.glow(sx, sy, 14.0, rgba(255, 210, 110, 255), pulse);
                d.rect(sx - 7, sy - 5, 14, 10, rgba(140, 100, 55, 255));
                d.recto(sx - 7, sy - 5, 14, 10, 1, rgba(210, 170, 90, 255));
                d.rect(sx - 2, sy - 1, 4, 3, rgba(230, 190, 80, 255));
            }
            _ => {}
        }
    }

    // monsters
    for m in &c.monsters {
        if m.zone != c.zone {
            continue;
        }
        let sx = px(m.x);
        let sy = py(m.y);
        let r = 4.0 + m.size * 3.5;
        let base = if m.boss { rgba(160, 40, 50, 255) } else { rgba(130, 70, 60, 255) };
        if m.boss {
            let pulse = 0.30 + 0.15 * c.t.sin();
            d.glow(sx, sy, r * 2.4, rgba(255, 50, 40, 255), pulse);
            d.ring(sx, sy, r + 3.0, 1, rgba(255, 90, 60, 255));
        }
        if m.enraged {
            d.ring(sx, sy, r + 1.5, 1, rgba(255, 160, 60, 255));
        }
        if m.humanoid {
            // enemy NPC: humanoid body + head instead of the blob
            d.rect(sx - 4, sy - 7, 8, 12, if m.boss { rgba(160, 40, 50, 255) } else { rgba(150, 62, 52, 255) });
            d.circle(sx, sy - 10, 3.5, rgba(235, 212, 188, 255));
        } else {
            d.circle(sx, sy, r, base);
            d.circle(sx, (sy as f32 - r * 0.25) as i32, r * 0.55, mix(base, rgba(255, 255, 255, 255), 0.25));
            // eyes
            d.circle(sx - 2, sy - 1, 1.0, rgba(255, 220, 120, 255));
            d.circle(sx + 2, sy - 1, 1.0, rgba(255, 220, 120, 255));
        }
        // hp bar — red once the monster has a target (aggroed, or fighting
        // back after being hit); blue while it wanders idle
        let frac = (m.hp / m.maxhp).clamp(0.0, 1.0);
        let bar_y = if m.humanoid { sy - 17 } else { sy - r as i32 - 8 };
        d.rect(sx - 8, bar_y, 16, 3, rgba(30, 10, 10, 255));
        d.rect(sx - 8, bar_y, (16.0 * frac) as i32, 3,
            if m.target != 0 { rgba(210, 50, 50, 255) } else { rgba(70, 140, 230, 255) });
        // name: bosses and enemy NPCs carry theirs
        let name = (m.boss || m.humanoid)
            .then(|| monster(&m.key).map(|md| md.name.to_string()).unwrap_or(m.key.clone()))
            .unwrap_or_default();
        if !name.is_empty() {
            let ny = if m.humanoid { sy - 24 } else { sy + r as i32 + 6 };
            d.textc(sx, ny, &name, 1, rgba(255, 120, 100, 255));
        }
    }

    // npcs
    for n in &c.npcs {
        let sx = px(n.x);
        let sy = py(n.y);
        d.rect(sx - 5, sy - 6, 10, 12, rgba(215, 215, 225, 255));
        d.circle(sx, sy - 8, 4.0, rgba(235, 220, 200, 255));
        d.textc(sx, sy - 18, &n.name, 1, rgba(240, 240, 250, 255));
        d.textc(sx, sy + 10, &n.role, 1, rgba(170, 190, 230, 255));
    }

    // projectiles
    for (wx, wy, is_mon) in &c.projs {
        d.circle(px(*wx), py(*wy), 2.5, if *is_mon { rgba(255, 90, 90, 255) } else { rgba(255, 220, 90, 255) });
    }

    // players
    for p in &c.players {
        if p.zone != c.zone {
            continue;
        }
        let sx = px(p.x);
        let sy = py(p.y);
        // KO-style enchant glow under + around
        let ench = p_eq_enchant(c, p.id);
        if ench > 0 {
            let gc = ench_color(ench);
            let pulse = 0.30 + 0.14 * (c.t * 2.5 + p.x).sin();
            d.glow(sx, sy + 4, 9.0 + ench as f32 * 1.6, gc, pulse);
            if ench >= 7 {
                d.glow(sx, sy + 4, 14.0 + ench as f32 * 1.8, gc, pulse * 0.5);
            }
            d.ring(sx, sy, 8.0, 1, mix(gc, rgba(255, 255, 255, 255), 0.4));
        }
        // mount sprite under the rider (drawn before the body so the rider
        // sits on top); run dust trails behind while actually moving
        if p.mount != 0 {
            draw_mount(d, sx, sy, p.facing, p.mount, p.anim == 1, c.t);
        }
        if p.running && p.anim == 1 {
            for i in 0..3 {
                let ph = (c.t * 7.0 + i as f32 * 2.1).sin();
                let k = 6.0 + i as f32 * 4.0;
                let bx = sx - (p.facing.cos() * k) as i32;
                let by = sy + 2 - (p.facing.sin() * k) as i32 + (ph * 1.5) as i32;
                let a = (40.0 + 50.0 * (ph * 0.5 + 0.5)) as u8;
                d.circle(bx, by, 2.0, rgba(200, 190, 170, a));
            }
        }
        if p.id == c.me {
            d.ring(sx, sy + 4, 9.0, 1, rgba(240, 240, 255, 200));
        }
        // body
        let cc = cls_color(p.cls);
        d.rect(sx - 4, sy - 6, 8, 11, cc);
        d.circle(sx, sy - 9, 4.5, rgba(232, 200, 170, 255));
        // weapon tick toward facing
        let fx2 = sx + (p.facing.cos() * 8.0) as i32;
        let fy2 = sy - 3 + (p.facing.sin() * 8.0) as i32;
        d.line(sx, sy - 3, fx2, fy2, 1, rgba(220, 220, 230, 255));
        // name + bars
        let mut nm = format!("{} {}", p.level, p.name);
        if p.bot {
            nm.push_str(" (bot)");
        }
        if p.gm {
            nm.push_str(" *");
        }
        let nc = if p.id == c.me {
            rgba(170, 225, 255, 255)
        } else if p.bot {
            rgba(160, 160, 180, 255)
        } else {
            rgba(235, 235, 245, 255)
        };
        d.textc(sx, sy - 22, &nm, 1, nc);
        // party leader crown next to the name: the anchor of a party wears it
        // (the leader's party id is their own pid). The font is ASCII-only, so
        // the crown is drawn from primitives — three spikes over a band — to
        // the left of the name.
        if p.party != 0 && p.party == p.id {
            let tw = nm.chars().count() as i32 * 6 - 6;
            let cx = sx - tw / 2 - 9;
            let cy = sy - 22;
            let gc = rgba(255, 205, 80, 255);
            d.rect(cx, cy + 4, 7, 3, gc);
            d.rect(cx, cy + 1, 1, 3, gc);
            d.rect(cx + 3, cy, 1, 4, gc);
            d.rect(cx + 6, cy + 1, 1, 3, gc);
        }
        let frac = (p.hp / p.maxhp).clamp(0.0, 1.0);
        d.rect(sx - 9, sy - 16, 18, 3, rgba(20, 20, 26, 255));
        // AI NPCs (bots) carry a blue bar; real players stay green. A bot
        // fighting back — attacked or aggroed, p.target is its fight-foe —
        // turns red.
        d.rect(sx - 9, sy - 16, (18.0 * frac) as i32, 3,
            if p.bot && p.target != 0 {
                rgba(210, 50, 50, 255)
            } else if p.bot {
                rgba(70, 140, 230, 255)
            } else {
                rgba(90, 200, 90, 255)
            });
        if p.dead {
            d.textc(sx, sy, "x_x", 1, rgba(255, 255, 255, 200));
        }
    }

    // crosshair / pick hint
    if c.panel == 0 {
        let tid = c.pick_target(inp.mouse_x, inp.mouse_y, vw, vh);
        if tid != 0 {
            if let Some(m) = c.monsters.iter().find(|m| m.id == tid) {
                let sx = px(m.x);
                let sy = py(m.y);
                d.ring(sx, sy, 9.0, 1, rgba(255, 255, 255, 160));
            } else if let Some(p) = c.players.iter().find(|p| p.id == tid) {
                // AI players are pickable too — they answer back
                let sx = px(p.x);
                let sy = py(p.y);
                d.ring(sx, sy, 9.0, 1, rgba(255, 255, 255, 160));
            }
        }
    }

    draw_fx(c, vw, vh, d, px, py);

    // flash overlay
    if c.fx.flash > 0.0 {
        let a = (c.fx.flash * 90.0).min(90.0) as u8;
        d.rect(0, 0, vw, vh, rgba((c.fx.flash_c >> 16 & 0xff) as u8, (c.fx.flash_c >> 8 & 0xff) as u8, (c.fx.flash_c & 0xff) as u8, a));
    }
}

/// Rideable-mount sprite (horse for now) drawn under the rider. Four-way
/// facing: east/west show the side view (head on the facing side); north/south
/// put the head + ears at the leading end of travel and the tail at the
/// trailing end — south (toward the camera) gets eyes, north shows the back of
/// the head. `bob` phases the gallop while moving. Future mount kinds vary
/// `coat` here — the body plan stays.
fn draw_mount(d: &mut DrawList, sx: i32, sy: i32, facing: f32, kind: u8, bob: bool, t: f32) {
    let coat = match kind {
        1 => rgba(150, 104, 56, 255), // horse
        _ => rgba(140, 140, 150, 255),
    };
    let dark = mix(coat, rgba(0, 0, 0, 255), 0.35);
    let by = if bob { (t * 7.0).sin().round() as i32 } else { 0 };
    let ax = facing.cos();
    let ay = facing.sin();
    if ay.abs() > ax.abs() {
        // north/south: head + ears at the leading end, tail at the trailing end
        // body (narrow + tall)
        d.rect(sx - 5, sy - 7 + by, 10, 12, coat);
        // legs flanking the body
        d.rect(sx - 7, sy - 1 + by, 3, 7, dark);
        d.rect(sx + 4, sy - 1 + by, 3, 7, dark);
        if ay > 0.0 {
            // south (down): tail above, head below with eyes (front view)
            d.line(sx, sy - 7 + by, sx, sy - 12 + by, 1, dark);
            d.rect(sx - 4, sy + 5 + by, 8, 6, coat);
            d.rect(sx - 4, sy + 11 + by, 2, 3, coat);
            d.rect(sx + 2, sy + 11 + by, 2, 3, coat);
            d.circle(sx - 2, sy + 8 + by, 1.0, rgba(20, 20, 24, 255));
            d.circle(sx + 2, sy + 8 + by, 1.0, rgba(20, 20, 24, 255));
        } else {
            // north (up): tail below, head above (back of head: no eyes)
            d.line(sx, sy + 5 + by, sx, sy + 10 + by, 1, dark);
            d.rect(sx - 4, sy - 13 + by, 8, 6, coat);
            d.rect(sx - 4, sy - 16 + by, 2, 3, coat);
            d.rect(sx + 2, sy - 16 + by, 2, 3, coat);
        }
    } else {
        // east/west: side view, head on the facing side
        let dir: f32 = if ax >= 0.0 { 1.0 } else { -1.0 };
        // legs
        d.rect(sx - 9, sy + 1 + by, 3, 8, dark);
        d.rect(sx - 4, sy + 1 + by, 3, 8, dark);
        d.rect(sx + 2, sy + 1 + by, 3, 8, dark);
        d.rect(sx + 6, sy + 1 + by, 3, 8, dark);
        // body
        d.rect(sx - 11, sy - 5 + by, 22, 8, coat);
        // neck + head on the facing side
        let hx = sx + (dir * 9.0) as i32;
        d.rect(hx - 3, sy - 13 + by, 7, 11, coat);
        // ears
        d.rect(hx - 3, sy - 16 + by, 2, 3, coat);
        d.rect(hx + 1, sy - 16 + by, 2, 3, coat);
        // mane + tail
        d.line(hx - (dir * 2.0) as i32, sy - 13 + by, hx - (dir * 4.0) as i32, sy - 4 + by, 1, dark);
        d.line(sx - (dir * 11.0) as i32, sy - 2 + by, sx - (dir * 14.0) as i32, sy + 3 + by, 1, dark);
        // eye
        d.circle(hx + (dir * 2.0) as i32, sy - 10 + by, 1.0, rgba(20, 20, 24, 255));
    }
}

/// max enchant level among a player's equipped items (KO glow driver)
fn p_eq_enchant(c: &Client, id: u32) -> u32 {
    if id == c.me {
        return c.eq.iter().map(|e| e.as_ref().map(|i| i.enchant).unwrap_or(0)).max().unwrap_or(0);
    }
    // remote players: server sends the max equipped enchant in ENT_UPD
    c.players.iter().find(|p| p.id == id).map(|p| p.max_ench).unwrap_or(0)
}
fn ench_color(e: u32) -> u32 {
    match e {
        1..=3 => rgba(110, 170, 255, 255),
        4..=6 => rgba(110, 240, 150, 255),
        7..=10 => rgba(255, 210, 80, 255),
        11..=15 => rgba(190, 110, 255, 255),
        _ => rgba(255, 110, 240, 255),
    }
}

fn draw_fx(c: &Client, vw: i32, vh: i32, d: &mut DrawList, px: impl Fn(f32) -> i32, py: impl Fn(f32) -> i32) {
    for p in &c.fx.parts {
        let k = 1.0 - p.t / p.maxt;
        let col = p.c & 0x00FF_FFFF | ((k * 255.0).min(255.0) as u32) << 24;
        d.circle(px(p.x), py(p.y), (p.size * k).max(0.5), col);
    }
    for t in &c.fx.texts {
        let a = if t.t > 1.0 { ((1.4 - t.t) * 255.0) as u32 } else { 255 };
        let col = t.c & 0x00FF_FFFF | a << 24;
        d.textc(px(t.x), py(t.y), &t.s, if t.big { 2 } else { 1 }, col);
    }
    if c.fx.parts.is_empty() && c.fx.texts.is_empty() {
        let _ = (vw, vh);
    }
}

// ---------------------------------------------------------------------------
// HUD
// ---------------------------------------------------------------------------
fn hud(c: &Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let me = c.my().cloned();
    // bottom-left bars
    let bx = 10;
    let by = vh - 74;
    d.rect(bx - 4, by - 6, 240, 72, rgba(12, 14, 24, 160));
    if let Some(p) = &me {
        d.text(bx, by - 2, &format!("{}  {}  Lv {}", p.name, CLS_NAMES[(p.cls % 3) as usize], p.level), 1, rgba(235, 235, 250, 255));
        // hp
        d.rect(bx, by + 12, 224, 10, rgba(40, 14, 14, 255));
        let hpw = ((p.hp / p.maxhp).clamp(0.0, 1.0) * 224.0) as i32;
        d.rect(bx, by + 12, hpw, 10, mix(rgba(200, 50, 40, 255), rgba(90, 190, 70, 255), (p.hp / p.maxhp).clamp(0.25, 1.0)));
        d.textc(bx + 112, by + 14, &format!("{}/{:}", p.hp as u32, p.maxhp as u32), 1, rgba(250, 250, 255, 255));
        // mp
        d.rect(bx, by + 26, 224, 6, rgba(14, 20, 46, 255));
        d.rect(bx, by + 26, ((p.mp / p.maxmp).clamp(0.0, 1.0) * 224.0) as i32, 6, rgba(80, 120, 230, 255));
        // xp
        let need = xp_to_next(c.level).max(1);
        d.rect(bx, by + 36, 224, 4, rgba(30, 26, 12, 255));
        d.rect(bx, by + 36, ((c.xp as f32 / need as f32).clamp(0.0, 1.0) * 224.0) as i32, 4, rgba(230, 190, 60, 255));
        d.text(bx, by + 46, &format!("{}g", c.gold), 1, rgba(255, 215, 80, 255));
        d.text(bx + 150, by + 46, &format!("tier {}", c.tier), 1, rgba(170, 190, 230, 255));
        // mount / run state — while ridden the run toggle is the gait switch,
        // so the line names the gait instead of on/off
        let ride = mount_def(p.mount).map(|m| m.name.to_lowercase()).unwrap_or_else(|| "foot".to_string());
        let gait = if p.mount != 0 {
            if p.running { "gallop" } else { "walk" }
        } else if p.running {
            "on"
        } else {
            "off"
        };
        d.text(bx, by + 57, &format!("ride: {}  run: {}", ride, gait), 1,
            if p.mount != 0 || p.running { rgba(200, 215, 245, 255) } else { rgba(130, 135, 165, 255) });
    }

    // ability bar — the cells are buttons for the class abilities (handle_input
    // fires them on a contact tap or a mouse click; the server owns the cooldown
    // and mp checks). A finger resting on, or the mouse hovering over, a cell
    // lights it up like every other button.
    let ab = abilities(c.cls);
    for i in 0..3 {
        let (x, y, w, h) = ability_cell(vw, vh, i as u8);
        let hot = inp.touches.iter().any(|t| in_rect(t.x, t.y, x, y, w, h))
            || in_rect(inp.mouse_x, inp.mouse_y, x, y, w, h);
        d.rect(x, y, w, h, rgba(20, 22, 36, if hot { 235 } else { 200 }));
        d.recto(
            x, y, w, h, 1,
            if hot { rgba(160, 165, 220, 255) } else { rgba(110, 115, 160, 255) },
        );
        d.textc(x + 18, y + 4, &ab[i as usize].name, 1, rgba(225, 225, 245, 255));
        d.textc(x + 18, y + 17, &format!("[{}]", i + 1), 1, rgba(150, 150, 180, 255));
        // cooldown overlay: dim the cell and count the remaining seconds down
        if let Some(p) = &me {
            if p.ab_cd[i as usize] > 0.0 {
                d.rect(x, y, w, h, rgba(8, 10, 20, 170));
                d.textc(x + 18, y + 9, &format!("{:.0}", p.ab_cd[i as usize].ceil()), 1, rgba(255, 220, 130, 255));
            }
        }
    }

    // minimap (top-left)
    let mw = 148;
    let mh = 104;
    let mx = 10;
    let my = 10;
    d.rect(mx - 2, my - 2, mw + 4, mh + 4, rgba(8, 10, 18, 200));
    d.recto(mx - 2, my - 2, mw + 4, mh + 4, 1, rgba(90, 95, 130, 255));
    if c.map_w > 0 {
        let stepx = (c.map_w as f32 / mw as f32).max(1.0);
        let stepy = (c.map_h as f32 / mh as f32).max(1.0);
        let mut yy = 0i32;
        while yy < c.map_h {
            let mut xx = 0i32;
            while xx < c.map_w {
                let i = (yy * c.map_w + xx) as usize;
                if i < c.biome.len() {
                    let sx = mx + (xx as f32 / stepx) as i32;
                    let sy = my + (yy as f32 / stepy) as i32;
                    d.rect(sx, sy, 2, 2, mix(biome_color(c.biome[i]), rgba(0, 0, 0, 255), 0.45));
                }
                xx += stepx as i32;
            }
            yy += stepy as i32;
        }
        // dots
        for pl in &c.players {
            if pl.zone != c.zone || pl.id == c.me {
                continue;
            }
            let sx = mx + (pl.x as f32 * mw as f32 / c.map_w as f32) as i32;
            let sy = my + (pl.y as f32 * mh as f32 / c.map_h as f32) as i32;
            d.circle(sx, sy, 1.5, rgba(255, 220, 90, 255));
        }
        for m in &c.monsters {
            if m.zone != c.zone {
                continue;
            }
            let sx = mx + (m.x as f32 * mw as f32 / c.map_w as f32) as i32;
            let sy = my + (m.y as f32 * mh as f32 / c.map_h as f32) as i32;
            d.circle(sx, sy, if m.boss { 2.5 } else { 1.5 }, rgba(255, 70, 60, 255));
        }
        if let Some(p) = &me {
            let sx = mx + (p.x as f32 * mw as f32 / c.map_w as f32) as i32;
            let sy = my + (p.y as f32 * mh as f32 / c.map_h as f32) as i32;
            d.circle(sx, sy, 2.0, rgba(255, 255, 255, 255));
        }
    }
    d.text(mx, my + mh + 4, &format!("zone {}", c.zone), 1, rgba(150, 150, 180, 255));

    // quest tracker (top-right)
    let mut qy = 12;
    for q in c.quests.iter().filter(|q| q.status == 1 || q.status == 2) {
        if qy > 90 {
            break;
        }
        let qd = QUESTS.iter().find(|qd| qd.key == q.key);
        if let Some(qd) = qd {
            let col = if q.status == 2 { rgba(120, 255, 180, 255) } else { rgba(200, 215, 245, 255) };
            let s = format!("{} {}/{}", qd.name, q.count, qd.count);
            d.text(vw - 10 - 160, qy, &s, 1, col);
        }
        qy += 10;
    }

    // chat (bottom-left, above bars)
    let cy0 = vh - 74 - c.chat_lines.len() as i32 * 11;
    for (i, l) in c.chat_lines.iter().enumerate().skip(c.chat_lines.len().saturating_sub(9)) {
        let a = (140 + 115 * (i as u32 + 1) / c.chat_lines.len().max(1) as u32).min(255);
        let c2 = (l.col & 0x00FF_FFFF) | a << 24;
        d.text(12, cy0 + i as i32 * 11, &l.text, 1, c2);
    }

    // boss bar (top center)
    if let Some(b) = c.monsters.iter().find(|m| m.zone == c.zone && m.boss) {
        let nm = monster(&b.key).map(|md| md.name.to_string()).unwrap_or(b.key.clone());
        let bw = 360;
        d.rect(vw / 2 - bw / 2, 8, bw, 16, rgba(14, 6, 8, 220));
        d.recto(vw / 2 - bw / 2, 8, bw, 16, 1, rgba(200, 60, 60, 255));
        d.rect(vw / 2 - bw / 2 + 1, 9, ((bw - 2) as f32 * (b.hp / b.maxhp).clamp(0.0, 1.0)) as i32, 14, rgba(170, 30, 40, 255));
        d.textc(vw / 2, 11, &format!("{}  {}/{:}", nm, b.hp as u32, b.maxhp as u32), 1, rgba(255, 235, 230, 255));
    }

    // ping + fps-ish (top-right under quests)
    d.text(vw - 60, 4, &format!("{:.0}ms", c.ping_ms), 1, rgba(120, 120, 150, 255));

    // death overlay
    if let Some(p) = &me {
        if p.dead {
            d.rect(0, 0, vw, vh, rgba(0, 0, 0, 140));
            d.textc(vw / 2, vh / 2 - 10, "YOU HAVE FALLEN", 3, rgba(255, 80, 80, 255));
            d.textc(vw / 2, vh / 2 + 18, "respawning at the save point ...", 1, rgba(220, 200, 200, 255));
        }
    }
}

// ============================================================================
// PANELS (inventory / quests / craft / shop / AH / GM / editor / build)
// ============================================================================
fn panel(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    match c.panel {
        1 => panel_inv(c, inp, vw, vh, d),
        2 => panel_quest(c, inp, vw, vh, d),
        3 => panel_craft(c, inp, vw, vh, d),
        5 => panel_gm(c, inp, vw, vh, d),
        6 => panel_shop(c, inp, vw, vh, d),
        7 => panel_ah(c, inp, vw, vh, d),
        8 => panel_editor(c, inp, vw, vh, d),
        9 => panel_build(c, inp, vw, vh, d),
        10 => panel_loot(c, inp, vw, vh, d),
        11 => panel_party(c, inp, vw, vh, d),
        12 => panel_social(c, inp, vw, vh, d),
        4 => panel_chat(c, inp, vw, vh, d),
        _ => {}
    }
}

/// button helper: returns true when clicked this frame — the mouse click edge
/// over the rect, or a finger contact that just landed on it (tap_hit)
fn btn(c: &mut Client, inp: &Inp, x: i32, y: i32, w: i32, h: i32, label: &str, d: &mut DrawList) -> bool {
    let hot = inp.mouse_x >= x && inp.mouse_x < x + w && inp.mouse_y >= y && inp.mouse_y < y + h;
    let col = if hot { rgba(64, 68, 110, 255) } else { rgba(30, 32, 52, 255) };
    d.rect(x, y, w, h, col);
    d.recto(x, y, w, h, 1, if hot { rgba(160, 170, 255, 255) } else { rgba(95, 100, 145, 255) });
    d.textc(x + w / 2, y + h / 2 - 3, label, 1, rgba(230, 232, 250, 255));
    let _ = c;
    // The contact path is what lets panel buttons fire while a stick finger
    // holds lmb — web latches lmb_edge only while !lmb, so a second finger's
    // tap never raises the mouse edge; tap_hit covers both paths (its mouse
    // clause is exactly `hot && lmb_edge`).
    tap_hit(inp, x, y, w, h)
}

fn panel_bg(d: &mut DrawList, x: i32, y: i32, w: i32, h: i32, title: &str) {
    d.rect(x, y, w, h, rgba(14, 16, 28, 235));
    d.recto(x, y, w, h, 1, rgba(100, 106, 155, 255));
    d.text(x + 10, y + 8, title, 1, rgba(230, 232, 250, 255));
}

// ---- options menu (Escape in the world) -------------------------------------
/// Modal overlay on top of the world + HUD + panels: RESUME / LOG OUT /
/// EXIT GAME. Escape (or RESUME) closes it; LOG OUT asks the server to save +
/// drop the character back to the selection screen; EXIT GAME asks the target
/// to stop the app (desktop leaves the loop, web closes socket + window).
fn options_menu(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    // dim the world behind the modal
    d.rect(0, 0, vw, vh, rgba(6, 8, 16, 180));
    let w = 300;
    let h = 240;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    d.rect(x, y, w, h, rgba(14, 16, 28, 245));
    d.recto(x, y, w, h, 1, rgba(100, 106, 155, 255));
    d.textc(vw / 2, y + 14, "OPTIONS", 1, rgba(230, 232, 250, 255));
    if !c.name.is_empty() {
        d.textc(vw / 2, y + 34, &format!("{}  ·  level {}", c.name, c.level), 1, rgba(150, 155, 185, 255));
    }
    let bw = 200;
    let bx = vw / 2 - bw / 2;
    let b_resume = btn(c, inp, bx, y + 62, bw, 30, "RESUME", d);
    let b_logout = btn(c, inp, bx, y + 102, bw, 30, "LOG OUT", d);
    let b_exit = btn(c, inp, bx, y + 142, bw, 30, "EXIT GAME", d);
    if b_resume { c.options_menu = false; }
    if b_logout { c.logout_to_selection(); }
    if b_exit { c.quit = true; }
    d.textc(vw / 2, y + h - 26, "ESC / RESUME closes  ·  LOG OUT returns to character selection", 1, rgba(120, 120, 150, 255));
}

// ---- inventory (panel 1) ----------------------------------------------------
fn panel_inv(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 340;
    let h = 300;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, &format!("inventory   [{}]g   (I to close)", c.gold));

    // equipment slots (KO glow frames)
    let slot_names = ["weapon", "armor", "trinket"];
    for s in 0..3 {
        let sx = x + 12 + s * 64;
        let sy = y + 30;
        let it = c.eq[s as usize].as_ref();
        let ench = it.map(|i| i.enchant).unwrap_or(0);
        let glow = if ench > 0 { ench_color(ench) } else { rgba(0, 0, 0, 0) };
        d.rect(sx, sy, 56, 56, rgba(22, 24, 40, 255));
        if ench > 0 {
            let pulse = 0.35 + 0.15 * c.t.sin();
            d.glow(sx + 28, sy + 28, 24.0 + ench as f32, glow, pulse);
            d.recto(sx, sy, 56, 56, 2, mix(glow, rgba(255, 255, 255, 255), 0.35));
        } else {
            d.recto(sx, sy, 56, 56, 1, rgba(95, 100, 145, 255));
        }
        d.textc(sx + 28, sy - 8, slot_names[s as usize], 1, rgba(150, 150, 180, 255));
        if let Some(it) = it {
            let rc = *rarity_color(&it.rarity);
            d.textc(sx + 28, sy + 18, &it.name.chars().take(9).collect::<String>(), 1, rc);
            if ench > 0 {
                d.textc(sx + 28, sy + 32, &format!("+{}", ench), 1, ench_color(ench));
            }
            stat_line(d, sx + 28, sy + 45, it);
        }
    }

    // inventory grid 8 x 5
    let gx = x + 14;
    let gy = y + 108;
    for i in 0..40 {
        let colx = i % 8;
        let row = i / 8;
        let sx = gx + colx * 40;
        let sy = gy + row * 32;
        let has = c.inv.get(i as usize).is_some();
        d.rect(sx, sy, 36, 28, if c.sel == i { rgba(56, 60, 100, 255) } else { rgba(22, 24, 40, 255) });
        d.recto(sx, sy, 36, 28, 1, rgba(80, 84, 125, 255));
        if let Some(it) = c.inv.get(i as usize) {
            let rc = *rarity_color(&it.rarity);
            if it.enchant > 0 {
                d.recto(sx, sy, 36, 28, 1, mix(rc, ench_color(it.enchant), 0.5));
            }
            let nm: String = it.name.chars().take(8).collect();
            d.textc(sx + 18, sy + 4, &nm, 1, rc);
            if it.count > 1 {
                d.textc(sx + 18, sy + 16, &format!("x{}", it.count), 1, rgba(170, 175, 200, 255));
            } else if it.enchant > 0 {
                d.textc(sx + 18, sy + 16, &format!("+{}", it.enchant), 1, ench_color(it.enchant));
            }
        }
        // click: select, or equip if already selected
        if hot_at(inp, sx, sy, 36, 28) && inp.lmb_edge {
            if has {
                if c.sel == i {
                    c.send_equip(i as u8);
                } else {
                    c.sel = i as i32;
                }
            } else {
                c.sel = -1;
            }
        }
    }

    // actions on selected
    let ay = y + h - 40;
    let sel = c.inv.get(c.sel as usize).cloned();
    if let Some(it) = sel {
        d.text(x + 12, ay - 14, &format!("{}  [{}]", it.name, slot_label(&it)), 1, *rarity_color(&it.rarity));
        if btn(c, inp, x + 12, ay, 76, 24, "EQUIP", d) {
            c.send_equip(c.sel as u8);
        }
        if btn(c, inp, x + 96, ay, 76, 24, "USE", d) {
            c.send_item_use(c.sel as u8);
        }
        if btn(c, inp, x + 180, ay, 76, 24, "SELL", d) {
            c.send_shop_sell(c.sel as u8);
        }
    }
}

// ---- loot (panel 10) ---------------------------------------------------------
fn panel_loot(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 340;
    let h = 300;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    let closer = if c.touch_on { "LOOT" } else { "ESC" };
    panel_bg(d, x, y, w, h, &format!("loot   [{}]g   ({} closes)", c.gold, closer));

    // TAKE ALL (header, right): the direct sweep — ground drops + every nearby
    // bag in one shot, what the L hotkey does on its own
    if btn(c, inp, x + w - 96, y + 6, 88, 20, "TAKE ALL", d) {
        c.send_loot();
    }

    // rows: every bag within the sim's sweep radius (2.5 tiles), nearest first;
    // kind 0 pile / 1 chest rows take their bag id. One aggregated "ground" row
    // (kind 2) carries the loose drops — ground items have no per-item wire
    // message, so that row's TAKE is the sweep like TAKE ALL.
    let mut rows: Vec<(f32, u32, u8, Vec<CItem>, f32)> = Vec::new();
    if let Some(mp) = c.my() {
        for b in &c.bags {
            if b.zone != c.zone {
                continue;
            }
            let dd = (b.x - mp.x) * (b.x - mp.x) + (b.y - mp.y) * (b.y - mp.y);
            if dd <= 6.25 {
                rows.push((dd, b.id, b.kind, b.items.clone(), 0.0));
            }
        }
        let mut gitems: Vec<CItem> = Vec::new();
        let mut gd = f32::MAX;
        for g in &c.ground {
            if g.zone != c.zone {
                continue;
            }
            let dd = (g.x - mp.x) * (g.x - mp.x) + (g.y - mp.y) * (g.y - mp.y);
            if dd <= 6.25 {
                gd = gd.min(dd);
                gitems.push(g.item.clone());
            }
        }
        if !gitems.is_empty() {
            rows.push((gd, 0, 2, gitems, 0.0));
        }
        // open party loot rolls near the player: one row per window. The roll
        // system decides who takes these — no TAKE button, just the item name and
        // the countdown. An item everyone PASSed resolves to the ground and becomes
        // takeable through the ground row.
        for r in &c.open_rolls {
            let dd = (r.x - mp.x) * (r.x - mp.x) + (r.y - mp.y) * (r.y - mp.y);
            if dd <= 6.25 {
                rows.push((dd, r.id, 3, vec![CItem { name: r.name.clone(), rarity: r.rarity, slot: r.slot, ..Default::default() }], r.deadline));
            }
        }
    }
    rows.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    if rows.is_empty() {
        d.text(x + 12, y + 34, "no treasure within reach —", 1, rgba(170, 175, 200, 255));
        d.text(x + 12, y + 46, "kill monsters or find a chest", 1, rgba(170, 175, 200, 255));
        return;
    }
    let mut yy = y + 32;
    // six rows fit the 300 px panel (32 + 6 * 44); anything past that stays
    // reachable through TAKE ALL
    for (_, id, kind, items, deadline) in rows.into_iter().take(6) {
        if kind == 3 {
            // an open party roll: the roll system decides who takes it — item name
            // (rarity-colored) + the countdown, no TAKE button
            let it = &items[0];
            d.text(x + 12, yy, &it.name, 1, *rarity_color(&it.rarity));
            let left = (deadline - c.t).max(0.0);
            d.text(x + w - 64, yy, &format!("{:.0}s", left.ceil()), 1, rgba(150, 155, 185, 255));
        } else {
            let label = match kind {
                1 => "chest",
                2 => "ground",
                _ => "pile",
            };
            d.text(x + 12, yy, &format!("{label} · {} items", items.len()), 1, rgba(225, 230, 255, 255));
            if btn(c, inp, x + w - 60, yy - 4, 48, 18, "TAKE", d) {
                if kind == 2 {
                    // loose drops: the sweep is the only take there is
                    c.send_loot();
                } else {
                    c.send_loot_bag(id);
                }
            }
            // item chips (rarity-colored), up to 6
            let mut ix = x + 12;
            for it in items.iter().take(6) {
                let nm: String = it.name.chars().take(7).collect();
                d.textc(ix + 22, yy + 24, &nm, 1, *rarity_color(&it.rarity));
                ix += 44;
            }
        }
        yy += 44;
    }
}

fn hot_at(inp: &Inp, x: i32, y: i32, w: i32, h: i32) -> bool {
    inp.mouse_x >= x && inp.mouse_x < x + w && inp.mouse_y >= y && inp.mouse_y < y + h
}
fn slot_label(it: &CItem) -> &str {
    match it.slot {
        0 => "weapon",
        1 => "armor",
        2 => "trinket",
        _ => "material",
    }
}
fn stat_line(d: &mut DrawList, cx: i32, y: i32, it: &CItem) {
    let mut parts: Vec<String> = Vec::new();
    if it.atk > 0.0 {
        parts.push(format!("atk{}", it.atk as u32));
    }
    if it.def > 0.0 {
        parts.push(format!("def{}", it.def as u32));
    }
    if it.hp > 0.0 {
        parts.push(format!("hp{}", it.hp as u32));
    }
    if it.mp > 0.0 {
        parts.push(format!("mp{}", it.mp as u32));
    }
    if it.val > 0 {
        parts.push(format!("{}g", it.val));
    }
    let joined = parts.join(" ");
    let s = if parts.is_empty() { "-" } else { joined.as_str() };
    d.textc(cx, y, s, 1, rgba(170, 175, 200, 255));
}

// ---- quests (panel 2) --------------------------------------------------------
fn panel_quest(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 360;
    let h = 260;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, "quests  (Q to close)");
    let mut yy = y + 32;
    if c.quests.is_empty() {
        d.text(x + 12, yy, "no quests yet — talk to quest givers (!) or check the quest board in town", 1, rgba(150, 150, 180, 255));
        yy += 12;
    }
    let qs: Vec<super::client::CQuest> = c.quests.clone();
    for q in qs.iter().take(8) {
        let qd = QUESTS.iter().find(|qd| qd.key == q.key);
        let (name, desc, target) = qd
            .map(|qd| (qd.name.to_string(), qd.desc.to_string(), format!("{}/{}", q.count, qd.count)))
            .unwrap_or_else(|| (q.key.clone(), "?".into(), q.count.to_string()));
        let stcol = match q.status {
            1 => rgba(200, 215, 245, 255),
            2 => rgba(120, 255, 180, 255),
            3 => rgba(140, 140, 160, 255),
            _ => rgba(255, 200, 120, 255),
        };
        d.text(x + 12, yy, &name, 1, stcol);
        d.text(x + 12, yy + 11, &desc, 1, rgba(150, 150, 175, 255));
        d.text(x + 240, yy, &target, 1, stcol);
        if q.status == 0 && btn(c, inp, x + w - 72, yy - 4, 58, 18, "ACCEPT", d) {
            c.send_quest_accept(&q.key);
        }
        if q.status == 1 && btn(c, inp, x + w - 72, yy - 4, 58, 18, "DROP", d) {
            c.send_quest_abandon(&q.key);
        }
        yy += 40;
    }
}

// ---- party (panel 11) ---------------------------------------------------------
/// Party panel: members (the leader gets a KICK per member), the invites and
/// join requests of the anchor view, and invite / join-request buttons for
/// nearby players. P toggles it (or the PARTY touch button).
fn panel_party(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 340;
    let h = 300;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, "party  (P to close)");
    let mut yy = y + 30;
    let my_row = c.party.iter().find(|r| r.target == c.me).cloned();
    // my party id: the anchor pid when a party exists, my own pid when solo
    let my_party = match &my_row {
        Some(r) if r.party != 0 => r.party,
        _ => c.me,
    };
    let in_party = my_row.as_ref().map(|r| r.party != 0).unwrap_or(false);
    // the leader (the anchor: party id == anchor pid) kicks members, and only
    // the leader answers join requests — a member row grows a KICK button
    let lead = in_party && my_party == c.me;
    // members: everyone sharing my party (solo: just me)
    let members: Vec<CPlayer> = c.players.iter().filter(|p| p.party == my_party || p.id == c.me).cloned().collect();
    d.text(x + 12, yy, &format!("members ({})", members.len()), 1, rgba(200, 215, 245, 255));
    if in_party && btn(c, inp, x + w - 72, yy - 4, 58, 18, "LEAVE", d) {
        c.send_party_leave();
    }
    yy += 15;
    for p in members.iter().take(6) {
        d.text(x + 12, yy, &format!("{}  {}  Lv {}", p.name, CLS_NAMES5[(p.cls % 5) as usize], p.level), 1, rgba(225, 225, 245, 255));
        if lead && p.id != c.me && btn(c, inp, x + w - 72, yy - 4, 58, 18, "KICK", d) {
            c.send_party_kick(p.id);
        }
        yy += if lead { 20 } else { 13 };
    }
    yy += 6;
    // invites aimed at me: someone's anchor list holds my pid
    let rows: Vec<CPartyRow> = c.party.clone();
    for row in rows.iter() {
        if row.target != c.me && row.invites.iter().any(|t| *t == c.me) {
            let name = c.players.iter().find(|p| p.id == row.target).map(|p| p.name.clone()).unwrap_or_else(|| "?".into());
            d.text(x + 12, yy, &format!("{name} invited you"), 1, rgba(255, 215, 120, 255));
            if btn(c, inp, x + w - 140, yy - 4, 58, 18, "JOIN", d) {
                c.send_party_inv_res(row.target, true);
            }
            if btn(c, inp, x + w - 72, yy - 4, 58, 18, "DROP", d) {
                c.send_party_inv_res(row.target, false);
            }
            yy += 22;
        }
    }
    // requests to me as anchor
    if let Some(mr) = &my_row {
        for r in mr.reqs.iter().take(4) {
            let name = c.players.iter().find(|p| p.id == *r).map(|p| p.name.clone()).unwrap_or_else(|| "?".into());
            d.text(x + 12, yy, &format!("{name} asks to join"), 1, rgba(255, 215, 120, 255));
            if btn(c, inp, x + w - 140, yy - 4, 58, 18, "JOIN", d) {
                c.send_party_res(*r, true);
            }
            if btn(c, inp, x + w - 72, yy - 4, 58, 18, "DROP", d) {
                c.send_party_res(*r, false);
            }
            yy += 22;
        }
    }
    // nearby players: invite the solo ones, ask to join the partied ones
    // (same zone — distance doesn't matter; the server checks the map)
    let nearby: Vec<CPlayer> = c.players.iter().filter(|p| p.zone == c.zone && p.id != c.me && p.party != my_party).cloned().collect();
    if !nearby.is_empty() {
        d.text(x + 12, yy, "nearby", 1, rgba(150, 155, 185, 255));
        yy += 14;
        for p in nearby.iter().take(4) {
            d.text(x + 12, yy, &p.name, 1, rgba(225, 225, 245, 255));
            if p.party != 0 {
                // already in a party: ask to join theirs instead of inviting
                if btn(c, inp, x + w - 72, yy - 4, 58, 18, "JOIN", d) {
                    c.send_party_req(p.id);
                }
            } else if btn(c, inp, x + w - 72, yy - 4, 58, 18, "INVITE", d) {
                c.send_party_invite(p.id);
            }
            yy += 14;
        }
    }
}

// ---- party notices ------------------------------------------------------------------
/// On-screen party notices outside the panel: banners at the top of the screen
/// for an invite aimed at me and a join request aimed at me as leader, until they
/// expire (8 s). apply_party_state queues them off the snapshot diff.
fn party_notices(c: &mut Client, vw: i32, d: &mut DrawList) {
    c.party_notices.retain(|n| n.t > c.t);
    if c.party_notices.is_empty() {
        return;
    }
    let mut y = 8;
    // newest at the bottom of the stack; the three newest stay on screen
    for n in c.party_notices.iter().rev().take(3) {
        let tw = n.text.chars().count() as i32 * 6;
        let bw = tw + 24;
        d.rect((vw - bw) / 2, y, bw, 20, rgba(24, 26, 44, 240));
        d.recto((vw - bw) / 2, y, bw, 20, 1, rgba(230, 190, 80, 200));
        d.textc(vw / 2, y + 6, &n.text, 1, rgba(255, 235, 190, 255));
        y += 24;
    }
}

// ---- loot roll windows ---------------------------------------------------------
/// Open NEED/GREED/OFFSPEC/PASS windows from party kills: one row per item,
/// four rule buttons each. The server resolves at the deadline; LootDone
/// removes the window.
fn loot_roll_window(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    if c.open_rolls.is_empty() {
        return;
    }
    let w = 470;
    let rh = 20;
    let rows = c.open_rolls.len().min(4);
    let h = 26 + rows as i32 * rh;
    let x = vw / 2 - w / 2;
    let y = vh - 34 - h - 8;
    panel_bg(d, x, y, w, h, "loot rolls");
    let mut yy = y + 26;
    let rolls: Vec<OpenRoll> = c.open_rolls.clone();
    for r in rolls.iter().take(rows) {
        let col = *rarity_color(&r.rarity);
        d.text(x + 12, yy, &r.name, 1, col);
        let left = (r.deadline - c.t).max(0.0);
        d.text(x + 150, yy, &format!("{:.0}s", left.ceil()), 1, rgba(150, 155, 185, 255));
        if btn(c, inp, x + 210, yy - 3, 58, 16, "NEED", d) {
            c.send_loot_roll(r.id, 0);
        }
        if btn(c, inp, x + 272, yy - 3, 58, 16, "GREED", d) {
            c.send_loot_roll(r.id, 1);
        }
        if btn(c, inp, x + 338, yy - 3, 66, 16, "OFFSPEC", d) {
            c.send_loot_roll(r.id, 2);
        }
        if btn(c, inp, x + 408, yy - 3, 50, 16, "PASS", d) {
            c.send_loot_roll(r.id, 3);
        }
        yy += rh;
    }
}

// ---- craft (panel 3) ----------------------------------------------------------
fn panel_craft(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 420;
    let h = 320;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, &format!("crafting  [{}]g  (C to close)", c.gold));
    let mut yy = y + 30;
    for (i, r) in RECIPES.iter().enumerate().take(7) {
        let ok = can_craft_ci(&c.inv, r, c.level);
        let namec = if ok { rgba(225, 230, 255, 255) } else { rgba(120, 122, 145, 255) };
        d.text(x + 12, yy, &format!("{} x{}", r.out, r.out_count), 1, namec);
        let mat: String = r
            .mat
            .iter()
            .map(|(k, n)| format!("{k}x{n}"))
            .collect::<Vec<_>>()
            .join("  ");
        d.text(x + 12, yy + 11, &format!("needs: {}  (lv {}+)", mat, r.min_level), 1, rgba(150, 150, 175, 255));
        if btn(c, inp, x + w - 72, yy - 3, 58, 18, "CRAFT", d) && ok {
            c.send_craft(i as u32);
        }
        yy += 38;
    }
}

/// can_craft over CItem (client-side mirror of lf_rpg::can_craft)
fn can_craft_ci(inv: &[CItem], r: &Recipe, level: u32) -> bool {
    if level < r.min_level {
        return false;
    }
    r.mat.iter().all(|(k, n)| {
        inv.iter().filter(|i| i.key == *k).map(|i| i.count).sum::<u32>() >= *n
    })
}

// ---- shop (panel 6) -----------------------------------------------------------
fn panel_shop(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 380;
    let h = 330;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, &format!("merchant  [{}]g  (H to close)", c.gold));
    let mut yy = y + 30;
    for (i, (name, price)) in SHOP_STOCK.iter().enumerate().take(8) {
        d.text(x + 12, yy, name, 1, rgba(225, 230, 255, 255));
        d.text(x + 210, yy, &format!("{}g", price), 1, rgba(255, 215, 80, 255));
        if btn(c, inp, x + w - 72, yy - 3, 58, 18, "BUY", d) {
            c.send_shop_buy(i as u32);
        }
        yy += 30;
    }
    d.text(x + 12, y + h - 20, "sell: open [I], select an item, hit SELL", 1, rgba(130, 132, 155, 255));
}

// ---- auction house (panel 7) ----------------------------------------------------
fn panel_ah(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 340;
    let h = 160;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, &format!("auction house  [{}]g", c.gold));
    d.text(x + 12, y + 36, "listings are world-shared and server-driven.", 1, rgba(170, 172, 195, 255));
    d.text(x + 12, y + 52, "trader bots list gear here — watch the AH", 1, rgba(170, 172, 195, 255));
    d.text(x + 12, y + 68, "announcements for sales arrive in chat.", 1, rgba(170, 172, 195, 255));
    let _ = inp;
}

// ---- GM (panel 5) ---------------------------------------------------------------
fn panel_gm(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 320;
    let h = 210;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, "GM tools  (G to close)");
    let my = c.my().cloned();
    d.text(x + 12, y + 28, &format!("you: {}  ({})", c.name, my.as_ref().map(|p| p.id).unwrap_or(0)), 1, rgba(200, 200, 230, 255));
    if btn(c, inp, x + 12, y + 46, 140, 22, "spawn bot: ally", d) {
        c.send_gm_spawn_bot(0, "", 0, 0, 1);
    }
    if btn(c, inp, x + 164, y + 46, 140, 22, "spawn bot: trader", d) {
        c.send_gm_spawn_bot(1, "", 1, 0, 1);
    }
    if btn(c, inp, x + 12, y + 74, 140, 22, "teleport to mouse", d) {
        if let (Some(_), Some(mp)) = (c.my(), c.my()) {
            let _ = mp;
            // tile under mouse
            let wx = (inp.mouse_x + c.cam_x as i32 - vw / 2) / TILE;
            let wy = (inp.mouse_y + c.cam_y as i32 - vh / 2) / TILE;
            c.send_gm_teleport(wx, wy);
        }
    }
    if btn(c, inp, x + 164, y + 74, 140, 22, "save character", d) {
        c.send_save_req();
    }
    d.text(x + 12, y + h - 22, "bots mimic real players: grind, restock, trade.", 1, rgba(130, 132, 155, 255));
}

// ---- build (panel 9) ---------------------------------------------------------------
fn panel_build(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 360;
    let h = 240;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, "building  (B to close) — click PLACE to build at mouse");
    let mut yy = y + 30;
    for (i, b) in BUILDS.iter().enumerate() {
        let cost: String = b.cost.iter().map(|(k, n)| format!("{k}x{n}")).collect::<Vec<_>>().join(" ");
        d.text(x + 12, yy, b.name, 1, rgba(225, 230, 255, 255));
        d.text(x + 12, yy + 11, &cost, 1, rgba(150, 150, 175, 255));
        if btn(c, inp, x + w - 92, yy - 3, 78, 18, "PLACE", d) {
            let wx = (inp.mouse_x + c.cam_x as i32 - vw / 2) / TILE;
            let wy = (inp.mouse_y + c.cam_y as i32 - vh / 2) / TILE;
            c.send_build(i as u8, wx, wy);
        }
        yy += 32;
    }
}

// ---- chat (panel 4) ---------------------------------------------------------------
fn panel_chat(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 440;
    let h = 280;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, "chat  (Enter to send, Esc to close)");

    // channel tabs: the selected channel is what SEND / ENTER sends on
    let tabs = ["GENERAL", "PARTY", "GLOBAL", "FRIENDS", "PRIVATE"];
    let chan_of = [0u8, 1, 2, 3, 4];
    for (i, t) in tabs.iter().enumerate() {
        let bx = x + 12 + i as i32 * 84;
        let sel = c.chat_chan == chan_of[i];
        let hot = inp.mouse_x >= bx && inp.mouse_x < bx + 80 && inp.mouse_y >= y + 22 && inp.mouse_y < y + 42;
        d.rect(bx, y + 22, 80, 20, if sel { rgba(64, 68, 110, 255) } else { rgba(30, 32, 52, 255) });
        d.recto(bx, y + 22, 80, 20, 1, if sel || hot { rgba(160, 170, 255, 255) } else { rgba(95, 100, 145, 255) });
        d.textc(bx + 40, y + 28, t, 1, rgba(230, 232, 250, 255));
        if tap_hit(inp, bx, y + 22, 80, 20) {
            c.chat_chan = chan_of[i];
        }
    }

    // messages: the selected channel's lines + system lines (chan 255 shows on
    // every tab)
    let rows: Vec<&ChatLine> = c.chat_lines.iter().filter(|l| l.chan == c.chat_chan || l.chan == 255).collect();
    let start = rows.len().saturating_sub(13);
    for (i, l) in rows.iter().enumerate().skip(start) {
        d.text(x + 12, y + 48 + (i - start) as i32 * 12, &l.text, 1, l.col);
    }

    // private target picker (PRIVATE tab only): online friends' characters and
    // other online players — tap a name to aim the private message at them
    if c.chat_chan == lf_net::CHAT_PRIVATE {
        let to_label = if c.chat_target.is_empty() {
            "message to: (pick a target)".to_string()
        } else {
            format!("message to: {}", c.chat_target)
        };
        d.text(x + 12, y + 206, &to_label, 1, rgba(150, 150, 180, 255));
        let mut targets: Vec<String> = Vec::new();
        for f in c.friends.iter().filter(|f| f.online && !f.char_name.is_empty()) {
            if targets.len() >= 5 {
                break;
            }
            if !targets.contains(&f.char_name) {
                targets.push(f.char_name.clone());
            }
        }
        for p in c.players.iter().filter(|p| !p.bot && p.id != c.me) {
            if targets.len() >= 5 {
                break;
            }
            if !targets.contains(&p.name) {
                targets.push(p.name.clone());
            }
        }
        for (i, t) in targets.iter().take(5).enumerate() {
            let bx = x + 12 + i as i32 * 80;
            let sel = c.chat_target == *t;
            d.rect(bx, y + 222, 76, 16, if sel { rgba(64, 68, 110, 255) } else { rgba(30, 32, 52, 255) });
            d.recto(bx, y + 222, 76, 16, 1, if sel { rgba(160, 170, 255, 255) } else { rgba(95, 100, 145, 255) });
            let nm: String = t.chars().take(10).collect();
            d.textc(bx + 38, y + 226, &nm, 1, rgba(230, 232, 250, 255));
            if tap_hit(inp, bx, y + 222, 76, 16) {
                c.chat_target = t.clone();
            }
        }
        if targets.is_empty() {
            d.text(x + 12, y + 226, "nobody online to message — add friends (O)", 1, rgba(130, 132, 155, 255));
        }
    }

    // input + SEND
    d.rect(x + 12, y + h - 34, w - 104, 22, rgba(24, 26, 44, 255));
    d.recto(x + 12, y + h - 34, w - 104, 22, 1, rgba(110, 116, 165, 255));
    d.text(x + 16, y + h - 31, &c.chat_buf, 1, rgba(235, 238, 255, 255));
    if btn(c, inp, x + w - 88, y + h - 34, 76, 22, "SEND", d) {
        let msg = c.chat_buf.clone();
        c.chat_buf.clear();
        if !msg.is_empty() {
            let target = c.chat_target.clone();
            c.send_chat_msg(c.chat_chan, &target, &msg);
        }
    }
}

// ---- friends / blocks (panel 12) ------------------------------------------------
fn panel_social(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 400;
    let h = 372;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, &format!("friends  (O to close)  [{}]", c.friends.len()));
    // header toggle: friends list <-> block list
    if btn(c, inp, x + w - 118, y + 5, 106, 18, &format!("BLOCKS ({})", c.blocks.len()), d) {
        c.social_view = 1 - c.social_view;
    }
    let mut yy = y + 30;
    if c.social_view == 0 {
        // friends: CHAT opens a private message, PARTY invites, DEL removes
        d.text(x + 12, yy, &format!("friends ({})", c.friends.len()), 1, rgba(200, 205, 235, 255));
        yy += 18;
        // add a friend by typing their character name — online or offline,
        // any distance: ENTER or ADD sends it, and the server resolves the
        // character's owning account (handle_input feeds social_buf)
        d.rect(x + 12, yy - 4, w - 100, 22, rgba(24, 26, 44, 255));
        d.recto(x + 12, yy - 4, w - 100, 22, 1, rgba(110, 116, 165, 255));
        if c.social_buf.is_empty() {
            d.text(x + 16, yy - 1, "type a character name...", 1, rgba(120, 124, 155, 255));
        } else {
            d.text(x + 16, yy - 1, &c.social_buf, 1, rgba(235, 238, 255, 255));
        }
        if btn(c, inp, x + w - 84, yy - 4, 72, 22, "ADD", d) {
            let name = c.social_buf.trim().to_string();
            c.social_buf.clear();
            if !name.is_empty() {
                c.send_friend_add_name(&name);
            }
        }
        yy += 26;
        let rows: Vec<CFriend> = c.friends.iter().take(8).cloned().collect();
        for f in rows {
            let label = if f.online && !f.char_name.is_empty() {
                format!("{} ({})", f.char_name, f.account)
            } else {
                format!("{} (offline)", f.account)
            };
            let label: String = label.chars().take(18).collect();
            d.text(x + 12, yy, &label, 1, if f.online { rgba(235, 235, 245, 255) } else { rgba(150, 150, 175, 255) });
            if btn(c, inp, x + w - 192, yy - 4, 58, 18, "CHAT", d) {
                // online friends aim at their character; offline ones at the
                // account — the server stores the PM and delivers it on login
                c.chat_target = if f.online && !f.char_name.is_empty() { f.char_name.clone() } else { f.account.clone() };
                c.chat_chan = lf_net::CHAT_PRIVATE;
                c.panel = 4;
            }
            if btn(c, inp, x + w - 132, yy - 4, 58, 18, "PARTY", d) {
                // invite the friend's character when they're on right now
                let pid = c.players.iter().find(|p| !p.bot && p.name == f.char_name).map(|p| p.id);
                if let Some(pid) = pid {
                    c.send_party_invite(pid);
                }
            }
            if btn(c, inp, x + w - 72, yy - 4, 58, 18, "DEL", d) {
                c.send_friend_del(&f.account);
            }
            yy += 20;
        }
        // online players: add to friends / block
        yy += 6;
        d.text(x + 12, yy, "online", 1, rgba(200, 205, 235, 255));
        yy += 18;
        let online: Vec<(u32, String)> =
            c.players.iter().filter(|p| !p.bot && p.id != c.me).take(4).map(|p| (p.id, p.name.clone())).collect();
        for (pid, name) in online {
            d.text(x + 12, yy, &name, 1, rgba(235, 235, 245, 255));
            if btn(c, inp, x + w - 132, yy - 4, 58, 18, "ADD", d) {
                c.send_friend_add(pid);
            }
            if btn(c, inp, x + w - 72, yy - 4, 58, 18, "BLOCK", d) {
                c.send_block_add(pid);
            }
            yy += 20;
        }
    } else {
        // blocks: unblock to restore chat + party invites + private messages
        d.text(x + 12, yy, &format!("blocks ({})", c.blocks.len()), 1, rgba(200, 205, 235, 255));
        yy += 18;
        let rows: Vec<CBlock> = c.blocks.iter().take(10).cloned().collect();
        for b in rows {
            let label = if !b.char_name.is_empty() {
                format!("{} ({})", b.char_name, b.account)
            } else {
                b.account.clone()
            };
            let label: String = label.chars().take(18).collect();
            d.text(x + 12, yy, &label, 1, rgba(235, 235, 245, 255));
            if btn(c, inp, x + w - 132, yy - 4, 58, 18, "UNBLOCK", d) {
                c.send_block_del(&b.account);
            }
            yy += 20;
        }
    }
    d.text(x + 12, y + h - 14, "type a name to add a friend · CHAT messages · PARTY invites", 1, rgba(130, 132, 155, 255));
}

// ---- level editor (panel 8, GM only) ---------------------------------------------
const BIOME_TOOLS: [(u8, &str); 12] = [
    (B_GRASS, "grass"),
    (B_FOREST, "forest"),
    (B_DESERT, "desert"),
    (B_SNOW, "snow"),
    (B_SWAMP, "swamp"),
    (B_WATER, "water"),
    (B_ROAD, "road"),
    (B_PLAZA, "plaza"),
    (B_COURT, "court"),
    (B_STONE, "stone"),
    (B_ARENA, "arena"),
    (B_INNER, "inner"),
];
const NODE_TOOLS: [(u8, &str); 7] = [
    (N_WOOD, "wood"),
    (N_STONE, "stone"),
    (N_IRON, "iron"),
    (N_HERB, "herb"),
    (N_SLIME, "slime"),
    (N_GEM, "gem"),
    (255, "del"),
];

fn panel_editor(c: &mut Client, inp: &Inp, vw: i32, vh: i32, d: &mut DrawList) {
    let w = 470;
    let h = 330;
    let x = vw / 2 - w / 2;
    let y = vh / 2 - h / 2;
    panel_bg(d, x, y, w, h, "LEVEL EDITOR (F9 close) — GM only. edits apply live + save to zone deltas");

    // mode row: tile | node | solid | portal | camp
    let modes = ["TILE", "NODE", "SOLID", "PORTAL", "CAMP"];
    for (i, m) in modes.iter().enumerate() {
        if btn(c, inp, x + 12 + i as i32 * 66, y + 26, 60, 18, m, d) {
            c.sel = if c.sel == i as i32 { -1 } else { i as i32 };
        }
    }
    let mode = if (0..5).contains(&c.sel) { c.sel } else { 0 };

    // tool row
    let ty0 = y + 50;
    if mode == 0 {
        for (i, (b, nm)) in BIOME_TOOLS.iter().enumerate() {
            let bx = x + 12 + i as i32 * 37;
            d.rect(bx, ty0, 34, 22, if c.sel == i as i32 + 100 { rgba(70, 74, 120, 255) } else { rgba(24, 26, 42, 255) });
            d.recto(bx, ty0, 34, 22, 1, rgba(95, 100, 145, 255));
            d.rect(bx + 4, ty0 + 3, 26, 8, biome_color(*b));
            d.textc(bx + 17, ty0 + 13, nm, 1, rgba(180, 182, 210, 255));
            if hot_at(inp, bx, ty0, 34, 22) && inp.lmb_edge {
                c.sel = i as i32 + 100;
            }
        }
    } else if mode == 1 {
        for (i, (_n, nm)) in NODE_TOOLS.iter().enumerate() {
            let bx = x + 12 + i as i32 * 52;
            if btn(c, inp, bx, ty0, 48, 22, nm, d) {
                c.sel = i as i32 + 200;
            }
        }
    }

    // actions
    let ay = y + 80;
    let wx = (inp.mouse_x + c.cam_x as i32 - vw / 2) / TILE;
    let wy = (inp.mouse_y + c.cam_y as i32 - vh / 2) / TILE;
    d.text(x + 12, ay, &format!("cursor: tile ({}, {}) zone {}", wx, wy, c.zone), 1, rgba(150, 150, 180, 255));
    if btn(c, inp, x + w - 190, ay - 4, 86, 20, "SAVE ZONE", d) {
        c.send_save_level(c.zone);
    }
    if btn(c, inp, x + w - 100, ay - 4, 86, 20, "RESET ZONE", d) {
        c.send_reset_level(c.zone);
    }

    // paint hint + live paint (LMB in world area)
    if inp.lmb && inp.lmb_edge {
        if inp.mouse_x < x || inp.mouse_x > x + w || inp.mouse_y < y || inp.mouse_y > y + h {
            // click in world: apply editor action at cursor tile
            if c.sel >= 100 && c.sel < 100 + 12 {
                let b = BIOME_TOOLS[(c.sel - 100) as usize].0;
                c.send_edit_tile(c.zone, wx, wy, b, 0, 0);
            } else if c.sel >= 200 {
                let n = NODE_TOOLS[(c.sel - 200) as usize].0;
                c.send_edit_node(c.zone, wx, wy, n);
            } else if c.sel == 2 {
                // solid toggle: re-read current solid under cursor
                let i = (wy * c.map_w + wx) as usize;
                let cur = if i < c.solid.len() { c.solid[i] } else { 0 };
                let b = if i < c.biome.len() { c.biome[i] } else { B_GRASS };
                c.send_edit_tile(c.zone, wx, wy, b, if cur == 1 { 0 } else { 1 }, 0);
            } else if c.sel == 3 {
                c.send_edit_portal(c.zone, wx, wy, c.zone + 1);
            } else if c.sel == 4 {
                c.send_edit_camp(c.zone, wx, wy);
            }
        }
    }
    d.text(x + 12, y + h - 22, "LMB world tile to paint (mode+tool). PORTAL target = zone+1. RESET restores seed baseline.", 1, rgba(130, 132, 155, 255));
}

// ============================================================================
// end of panels
// ============================================================================

// ============================================================================
// Touch stick tests — the floating-stick classifier (touch_state) in isolation
// ============================================================================
#[cfg(test)]
mod stick_tests {
    use super::*;
    use crate::client::Client;

    fn inp(touches: Vec<Touch>) -> Inp {
        Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse_x: 0,
            mouse_y: 0,
            lmb: false,
            rmb: false,
            lmb_edge: false,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches,
        }
    }

    fn near(a: (f32, f32), b: (f32, f32), eps: f32) -> bool {
        (a.0 - b.0).abs() <= eps && (a.1 - b.1).abs() <= eps
    }

    /// A thumb landing inside the zone anchors there: the stick vector is
    /// measured from the anchor, not the zone center.
    #[test]
    fn stick_anchors_at_touch_down() {
        let mut c = Client::default();
        // land 30 px above the zone center, drag 40 px right of the anchor
        let mut i = inp(vec![Touch { id: 1, x: STICK_CX, y: STICK_CY - 30 , down: false }]);
        touch_state(&mut c, &i);
        assert_eq!(c.stick_anchor, Some((1, STICK_CX, STICK_CY - 30)));
        i.touches[0].x = STICK_CX + 40;
        for _ in 0..25 {
            touch_state(&mut c, &i);
        }
        // anchor-relative: (40, 0)/R. A center-relative stick would carry the
        // -30 px vertical offset (vy ≈ -0.48) instead of 0.
        let ts = touch_state(&mut c, &i);
        assert!(near(ts.stick, (40.0 / 62.0, 0.0), 0.01), "{:?}", ts.stick);
    }

    /// A finger dragged past the rim keeps the stick at full magnitude in the
    /// drag direction instead of dropping it (hold-drag, no lift-off).
    #[test]
    fn stick_holds_past_the_rim() {
        let mut c = Client::default();
        let mut i = inp(vec![Touch { id: 1, x: STICK_CX, y: STICK_CY , down: false }]);
        touch_state(&mut c, &i);
        i.touches[0].x = STICK_CX + 300; // way outside the zone
        for _ in 0..25 {
            touch_state(&mut c, &i);
        }
        let ts = touch_state(&mut c, &i);
        assert!(near(ts.stick, (1.0, 0.0), 0.01), "{:?}", ts.stick);
        assert!(c.stick_anchor.is_some());
    }

    /// Releasing the stick finger clears the anchor and eases the vector and
    /// knob back to zero — a glide to a stop, not a snap.
    #[test]
    fn stick_eases_out_on_release() {
        let mut c = Client::default();
        let mut i = inp(vec![Touch { id: 1, x: STICK_CX, y: STICK_CY , down: false }]);
        touch_state(&mut c, &i);
        // drag 40 px off the anchor, let the vector settle
        i.touches[0].x = STICK_CX + 40;
        for _ in 0..15 {
            touch_state(&mut c, &i);
        }
        assert!(c.stick_vec.0 > 0.5, "{}", c.stick_vec.0);
        // finger up
        i.touches.clear();
        for _ in 0..25 {
            touch_state(&mut c, &i);
        }
        let ts = touch_state(&mut c, &i);
        assert!(c.stick_anchor.is_none());
        assert!(near(ts.stick, (0.0, 0.0), 0.02), "{:?}", ts.stick);
        assert!(near(c.stick_knob, (0.0, 0.0), 2.0), "{:?}", c.stick_knob);
    }

    /// Tremor resting on the anchor is ignored (deadzone); past it the stick
    /// ramps proportionally to the drag distance.
    #[test]
    fn stick_deadzone_and_ramp() {
        let mut c = Client::default();
        let mut i = inp(vec![Touch { id: 1, x: STICK_CX, y: STICK_CY , down: false }]);
        touch_state(&mut c, &i);
        let ts = touch_state(&mut c, &i);
        assert!(near(ts.stick, (0.0, 0.0), 0.001), "{:?}", ts.stick);
        // 20 px out (0.32 of R): past the deadzone, partial magnitude
        i.touches[0].x = STICK_CX + 20;
        for _ in 0..25 {
            touch_state(&mut c, &i);
        }
        let ts = touch_state(&mut c, &i);
        assert!(near(ts.stick, (20.0 / 62.0, 0.0), 0.01), "{:?}", ts.stick);
    }

    /// The knob eases toward the raw finger offset clamped to the rim — drag
    /// far past the zone and the knob parks on the rim, not at the finger.
    #[test]
    fn knob_follows_and_clamps_to_rim() {
        let mut c = Client::default();
        let mut i = inp(vec![Touch { id: 1, x: STICK_CX, y: STICK_CY , down: false }]);
        touch_state(&mut c, &i);
        i.touches[0].x = STICK_CX + 200;
        for _ in 0..25 {
            touch_state(&mut c, &i);
        }
        assert!(near(c.stick_knob, (62.0, 0.0), 1.0), "{:?}", c.stick_knob);
    }

    /// A second finger landing in the zone while the stick is anchored does not
    /// steal it; when the stick finger lifts, the zone finger takes over.
    #[test]
    fn stick_handoff_to_second_finger() {
        let mut c = Client::default();
        let mut i = inp(vec![
            Touch { id: 1, x: STICK_CX, y: STICK_CY , down: false },
            Touch { id: 2, x: STICK_CX + 20, y: STICK_CY , down: false },
        ]);
        touch_state(&mut c, &i);
        assert_eq!(c.stick_anchor, Some((1, STICK_CX, STICK_CY)));
        // stick finger lifts; the zone finger is promoted at its position
        i.touches.retain(|t| t.id != 1);
        touch_state(&mut c, &i);
        assert_eq!(c.stick_anchor, Some((2, STICK_CX + 20, STICK_CY)));
        // drag the promoted finger 30 px right of its anchor
        i.touches[0].x = STICK_CX + 50;
        for _ in 0..25 {
            touch_state(&mut c, &i);
        }
        let ts = touch_state(&mut c, &i);
        assert!(near(ts.stick, (30.0 / 62.0, 0.0), 0.01), "{:?}", ts.stick);
    }
}

#[cfg(test)]
mod kb_tests {
    use super::*;
    use crate::client::Client;

    /// One frame with a single contact tapping (x, y): the contact latches
    /// lmb like a touch begin, so the in-canvas buttons hit-test it.
    fn tap_frame(c: &mut Client, x: i32, y: i32) {
        let inp = Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse_x: x,
            mouse_y: y,
            lmb: true,
            rmb: false,
            lmb_edge: true,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches: vec![Touch { id: 1, x, y, down: true }],
        };
        let mut d = DrawList::default();
        draw_frame(c, &inp, 960, 600, &mut d);
    }

    // keyboard geometry: kw=400 centered -> kx=280; ky = 600-190 = 410;
    // rows step 36. Row 3 (CAPS/DEL) width 382 -> x0 = 289; row 4 (?123/OK)
    // width 367 -> x0 = 296; symbols row 4 (ABC/SPC/DEL/OK) width 197 ->
    // x0 = 381.

    /// CAPS toggles sticky caps: the tap flips kb_caps until tapped again.
    #[test]
    fn caps_key_toggles_letter_case() {
        let mut c = Client::default();
        c.scene = Scene::Login;
        c.auth_field = 1;
        c.kb_open = true;
        // row 3 CAPS key: x 289..333, y 492..522
        tap_frame(&mut c, 311, 500);
        assert!(c.kb_caps, "CAPS tap did not toggle caps on");
        tap_frame(&mut c, 311, 500);
        assert!(!c.kb_caps, "CAPS tap did not toggle caps off");
    }

    /// ?123 swaps the letter rows for the symbols page; ABC swaps back.
    #[test]
    fn symbols_page_swaps_rows() {
        let mut c = Client::default();
        c.scene = Scene::Login;
        c.auth_field = 1;
        c.kb_open = true;
        // row 4 ?123 key: x 296..340, y 528..558
        tap_frame(&mut c, 318, 540);
        assert!(c.kb_sym, "?123 tap did not open the symbols page");
        // symbols row 4 ABC key: x 381..425, same row band
        tap_frame(&mut c, 400, 540);
        assert!(!c.kb_sym, "ABC tap did not return to letters");
    }

    /// The password field keeps case and symbols — case-sensitive logins.
    #[test]
    fn password_keeps_case_and_symbols() {
        let mut c = Client::default();
        c.scene = Scene::Login;
        c.auth_field = 1;
        kb_push(&mut c, 'H');
        kb_push(&mut c, 'a');
        kb_push(&mut c, '#');
        kb_push(&mut c, ' ');
        assert_eq!(c.account_pass, "Ha# ");
    }

    /// The username field mirrors handle_input: alphanumerics, '-' and '_'
    /// only — a symbol key pressed while username is focused does nothing.
    #[test]
    fn username_filters_symbols() {
        let mut c = Client::default();
        c.scene = Scene::Login;
        c.auth_field = 0;
        kb_push(&mut c, '@');
        kb_push(&mut c, 'b');
        kb_push(&mut c, '_');
        kb_push(&mut c, '-');
        assert_eq!(c.account_name, "b_-");
    }

    /// While the friends panel is open the keyboard feeds the add-friend
    /// field; otherwise it feeds the chat buffer.
    #[test]
    fn world_keys_route_to_the_open_text_field() {
        let mut c = Client::default();
        c.scene = Scene::World;
        c.panel = 12;
        kb_push(&mut c, 'a');
        assert_eq!(c.social_buf, "a", "the friends panel owns the keyboard");
        kb_back(&mut c);
        assert_eq!(c.social_buf, "");
        c.panel = 4;
        kb_push(&mut c, 'b');
        assert_eq!(c.chat_buf, "b", "the chat panel keeps the chat buffer");
    }
}

#[cfg(test)]
mod multitouch_tests {
    use super::*;
    use crate::client::Client;
    use crate::client::CBag;
    use lf_net::{M_ABILITY, M_ATTACK, M_MOUNT, M_LOOT, M_LOOT_BAG, M_RUN};

    /// One frame with the given contacts. lmb stays true and the mouse edge
    /// is off — that is the stick-held state on both targets (the web latches
    /// lmb_edge only while !lmb), so every button fire below must come through
    /// the per-contact path.
    fn frame(c: &mut Client, touches: Vec<Touch>, lmb_edge: bool, mouse: (i32, i32)) {
        let inp = Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse_x: mouse.0,
            mouse_y: mouse.1,
            lmb: true,
            rmb: false,
            lmb_edge,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches,
        };
        let mut d = DrawList::default();
        draw_frame(c, &inp, 960, 600, &mut d);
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

    fn sent(c: &Client) -> Vec<(u16, Vec<u8>)> {
        c.tx
            .iter()
            .map(|f| (u16::from_le_bytes([f[0], f[1]]), f[4..].to_vec()))
            .collect()
    }

    /// The stick finger holds the zone (lmb latched, no mouse edge) while a
    /// second finger taps RUN: the per-contact path fires the toggle.
    #[test]
    fn stick_hold_plus_second_finger_taps_run() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        frame(
            &mut c,
            vec![
                Touch { id: 1, x: STICK_CX, y: STICK_CY, down: true },
                Touch { id: 2, x: BTN_RUN.0, y: BTN_RUN.1, down: true },
            ],
            false,
            (STICK_CX, STICK_CY),
        );
        let f = sent(&c);
        assert!(
            f.iter().any(|(id, p)| *id == M_RUN && p.first() == Some(&1)),
            "{f:?}"
        );
    }

    /// Two fingers tap RUN and RIDE in the same frame: the independent checks
    /// fire both buttons (a chained else-if would drop the second).
    #[test]
    fn two_fingers_two_buttons_same_frame() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        frame(
            &mut c,
            vec![
                Touch { id: 1, x: BTN_RUN.0, y: BTN_RUN.1, down: true },
                Touch { id: 2, x: BTN_RIDE.0, y: BTN_RIDE.1, down: true },
            ],
            false,
            (BTN_RUN.0, BTN_RUN.1),
        );
        let f = sent(&c);
        assert!(
            f.iter().any(|(id, p)| *id == M_RUN && p.first() == Some(&1)),
            "{f:?}"
        );
        assert!(
            f.iter().any(|(id, p)| *id == M_MOUNT && p.first() == Some(&1)),
            "{f:?}"
        );
    }

    /// Two fingers landing on the SAME button fire it once (the tap is a bool,
    /// not per contact).
    #[test]
    fn two_fingers_same_button_fire_once() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        frame(
            &mut c,
            vec![
                Touch { id: 1, x: BTN_RUN.0, y: BTN_RUN.1, down: true },
                Touch { id: 2, x: BTN_RUN.0 + 5, y: BTN_RUN.1, down: true },
            ],
            false,
            (BTN_RUN.0, BTN_RUN.1),
        );
        let f = sent(&c);
        assert_eq!(f.iter().filter(|(id, _)| *id == M_RUN).count(), 1, "{f:?}");
    }

    /// A second finger taps ATK while the stick finger holds: the contact tap
    /// raises the attack edge — update() consumes it and sends the attack
    /// (no monster in range, target 0).
    #[test]
    fn atk_button_contact_tap_attacks() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        frame(
            &mut c,
            vec![
                Touch { id: 1, x: STICK_CX, y: STICK_CY, down: true },
                Touch { id: 2, x: BTN_ATK.0, y: BTN_ATK.1, down: true },
            ],
            false,
            (STICK_CX, STICK_CY),
        );
        let f = sent(&c);
        assert!(f.iter().any(|(id, _)| *id == M_ATTACK), "{f:?}");
    }

    /// A second finger taps LOOT while the stick finger holds: the contact tap
    /// opens the loot LIST (panel 10) instead of sweeping everything with a
    /// direct M_LOOT.
    #[test]
    fn loot_button_tap_opens_the_loot_list() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        frame(
            &mut c,
            vec![
                Touch { id: 1, x: STICK_CX, y: STICK_CY, down: true },
                Touch { id: 2, x: BTN_LOOT.0, y: BTN_LOOT.1, down: true },
            ],
            false,
            (STICK_CX, STICK_CY),
        );
        assert_eq!(c.panel, 10, "the LOOT tap must open the loot list");
        let f = sent(&c);
        assert!(!f.iter().any(|(id, _)| *id == M_LOOT), "no direct sweep: {f:?}");
    }

    /// Tapping LOOT again while the list is open closes it (the button toggles
    /// the list) — and still sends no sweep.
    #[test]
    fn loot_button_tap_again_closes_the_list() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        c.panel = 10;
        frame(
            &mut c,
            vec![
                Touch { id: 1, x: STICK_CX, y: STICK_CY, down: true },
                Touch { id: 2, x: BTN_LOOT.0, y: BTN_LOOT.1, down: true },
            ],
            false,
            (STICK_CX, STICK_CY),
        );
        assert_eq!(c.panel, 0, "the second LOOT tap must close the list");
        let f = sent(&c);
        assert!(!f.iter().any(|(id, _)| *id == M_LOOT), "{f:?}");
    }

    /// The loot list's TAKE fires on a contact tap while the stick finger holds
    /// lmb (the btn() contact path): M_LOOT_BAG carries the bag id. Geometry:
    /// panel 340x300 centered -> (310, 150); first row TAKE = (590, 178, 48, 18).
    #[test]
    fn loot_take_fires_on_a_contact_tap() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        c.panel = 10;
        c.bags.push(CBag {
            id: 910,
            zone: 0,
            x: 1.0,
            y: 0.0,
            kind: 0,
            items: vec![CItem {
                key: "sword_wood".into(),
                name: "Wooden Sword".into(),
                kind: 0,
                slot: 0,
                rarity: 0,
                count: 1,
                atk: 3.0,
                def: 0.0,
                hp: 0.0,
                mp: 0.0,
                enchant: 0,
                val: 10,
            }],
        });
        frame(
            &mut c,
            vec![
                Touch { id: 1, x: STICK_CX, y: STICK_CY, down: true },
                Touch { id: 2, x: 600, y: 185, down: true },
            ],
            false,
            (STICK_CX, STICK_CY),
        );
        let want: Vec<u8> = 910u32.to_le_bytes().to_vec();
        let f = sent(&c);
        assert!(
            f.iter().any(|(id, p)| *id == M_LOOT_BAG && *p == want),
            "TAKE must send M_LOOT_BAG(910), got {f:?}"
        );
    }

    /// TAKE ALL in the panel header (554, 156, 88, 20) runs the direct sweep —
    /// the old LOOT-button behavior, kept as an explicit choice inside the list.
    #[test]
    fn loot_take_all_sweeps() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        c.panel = 10;
        frame(
            &mut c,
            vec![
                Touch { id: 1, x: STICK_CX, y: STICK_CY, down: true },
                Touch { id: 2, x: 590, y: 165, down: true },
            ],
            false,
            (STICK_CX, STICK_CY),
        );
        let f = sent(&c);
        assert!(f.iter().any(|(id, _)| *id == M_LOOT), "{f:?}");
    }

    /// Center of an ability-bar cell (the i-th of three, bottom-centre).
    fn cell_center(i: u8) -> (i32, i32) {
        let (x, y, w, h) = ability_cell(960, 600, i);
        (x + w / 2, y + h / 2)
    }

    /// A finger taps an ability-bar cell: the cell sends its ability — the
    /// touch path for the 1/2/3 hotkeys (the server owns the cd/mp checks).
    #[test]
    fn ability_bar_cell_tap_sends_the_ability() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        let (x, y) = cell_center(2);
        frame(&mut c, vec![Touch { id: 1, x, y, down: true }], false, (STICK_CX, STICK_CY));
        let f = sent(&c);
        let want: Vec<u8> = vec![2];
        assert!(
            f.iter().any(|(id, p)| *id == M_ABILITY && *p == want),
            "cell 3 tap must send M_ABILITY(2), got {f:?}"
        );
    }

    /// A stick finger keeps holding while a second finger taps an ability cell:
    /// the per-contact path fires (the stick hold never latches the edge).
    #[test]
    fn ability_bar_stick_hold_plus_tap_fires() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        let (x, y) = cell_center(0);
        frame(
            &mut c,
            vec![
                Touch { id: 1, x: STICK_CX, y: STICK_CY, down: true },
                Touch { id: 2, x, y, down: true },
            ],
            false,
            (STICK_CX, STICK_CY),
        );
        let f = sent(&c);
        let want: Vec<u8> = vec![0];
        assert!(
            f.iter().any(|(id, p)| *id == M_ABILITY && *p == want),
            "cell 1 tap must send M_ABILITY(0), got {f:?}"
        );
    }

    /// Two fingers landing on the SAME cell fire it once (the tap is a bool).
    #[test]
    fn ability_bar_two_fingers_same_cell_fire_once() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        let (x, y) = cell_center(1);
        frame(
            &mut c,
            vec![
                Touch { id: 1, x, y, down: true },
                Touch { id: 2, x: x + 5, y, down: true },
            ],
            false,
            (STICK_CX, STICK_CY),
        );
        let f = sent(&c);
        assert_eq!(f.iter().filter(|(id, _)| *id == M_ABILITY).count(), 1, "{f:?}");
    }

    /// An open panel blocks the cells — the touch mirror of the hotkey's
    /// `c.panel == 0` gate (a chat/loot panel must not cast behind it).
    #[test]
    fn ability_bar_gated_while_a_panel_is_open() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        c.panel = 1;
        let (x, y) = cell_center(0);
        frame(&mut c, vec![Touch { id: 1, x, y, down: true }], false, (STICK_CX, STICK_CY));
        let f = sent(&c);
        assert!(!f.iter().any(|(id, _)| *id == M_ABILITY), "a panel must block the cells: {f:?}");
    }

    /// The options menu is modal over the world: while it is open the cells
    /// stay blocked (the touch mirror of the frozen hotkeys).
    #[test]
    fn ability_bar_gated_while_the_options_menu_is_open() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        c.options_menu = true;
        let (x, y) = cell_center(1);
        frame(&mut c, vec![Touch { id: 1, x, y, down: true }], false, (STICK_CX, STICK_CY));
        let f = sent(&c);
        assert!(!f.iter().any(|(id, _)| *id == M_ABILITY), "the options menu must block the cells: {f:?}");
    }

    /// Mouse/pen players get the cells too: a click edge over a cell fires it
    /// (tap_hit's mouse clause) — the desktop client's mouse path, no touch
    /// contact needed.
    #[test]
    fn ability_bar_mouse_click_fires() {
        let mut c = Client::default();
        c.scene = Scene::World;
        rider(&mut c);
        let (x, y) = cell_center(2);
        frame(&mut c, vec![], true, (x, y));
        let f = sent(&c);
        let want: Vec<u8> = vec![2];
        assert!(
            f.iter().any(|(id, p)| *id == M_ABILITY && *p == want),
            "a mouse click on cell 3 must send M_ABILITY(2), got {f:?}"
        );
    }
}

#[cfg(test)]
mod options_menu_tests {
    use super::*;
    use crate::client::Client;
    use lf_net::M_LOGOUT;

    fn world() -> Client {
        let mut c = Client::default();
        c.scene = Scene::World;
        c.name = "hero".to_string();
        c.level = 5;
        c
    }

    fn frame(c: &mut Client, mouse: (i32, i32), lmb_edge: bool, escape_edge: bool) {
        let inp = Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: {
                let mut e = [false; 256];
                if escape_edge {
                    e[K_ESCAPE as usize] = true;
                }
                e
            },
            mouse_x: mouse.0,
            mouse_y: mouse.1,
            lmb: lmb_edge,
            rmb: false,
            lmb_edge,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches: Vec::new(),
        };
        let mut d = DrawList::default();
        draw_frame(c, &inp, 960, 600, &mut d);
    }

    fn sent(c: &Client) -> Vec<(u16, Vec<u8>)> {
        c.tx
            .iter()
            .map(|f| (u16::from_le_bytes([f[0], f[1]]), f[4..].to_vec()))
            .collect()
    }

    /// Escape in the world opens the options menu; Escape again closes it.
    #[test]
    fn escape_toggles_the_options_menu() {
        let mut c = world();
        frame(&mut c, (480, 300), false, true);
        assert!(c.options_menu, "Escape in the world opens the options menu");
        frame(&mut c, (480, 300), false, true);
        assert!(!c.options_menu, "Escape closes the options menu");
    }

    /// With a panel open, Escape closes the panel instead of opening the menu.
    #[test]
    fn escape_closes_an_open_panel_first() {
        let mut c = world();
        c.panel = 1;
        frame(&mut c, (480, 300), false, true);
        assert_eq!(c.panel, 0, "Escape closes the inventory panel");
        assert!(!c.options_menu, "and does not open the options menu");
        frame(&mut c, (480, 300), false, true);
        assert!(c.options_menu, "the next Escape opens the menu");
    }

    /// LOG OUT (282..312) sends M_LOGOUT sub 1 — the world-logout flavour that
    /// keeps the account binding — and lands on the character selection screen.
    #[test]
    fn logout_returns_to_selection() {
        let mut c = world();
        c.options_menu = true;
        frame(&mut c, (480, 295), true, false);
        assert!(!c.options_menu, "the menu closes on logout");
        assert_eq!(c.scene, Scene::Selection, "LOG OUT lands on character selection");
        let f = sent(&c);
        assert!(
            f.iter().any(|(id, p)| *id == M_LOGOUT && p.first() == Some(&1)),
            "M_LOGOUT must carry sub 1 (world logout), got {f:?}"
        );
    }

    /// EXIT GAME (322..352) raises the quit flag; the targets stop the app.
    #[test]
    fn exit_game_raises_the_quit_flag() {
        let mut c = world();
        c.options_menu = true;
        frame(&mut c, (480, 335), true, false);
        assert!(c.quit, "EXIT GAME raises the quit flag");
    }

    /// RESUME (242..272) just closes the menu — no wire frame, no scene change.
    #[test]
    fn resume_closes_without_leaving() {
        let mut c = world();
        c.options_menu = true;
        frame(&mut c, (480, 255), true, false);
        assert!(!c.options_menu, "RESUME closes the menu");
        assert!(c.tx.is_empty(), "RESUME must not send anything");
        assert_eq!(c.scene, Scene::World, "RESUME stays in the world");
    }

    /// One frame with a single finger contact at (x, y) — the touch path for
    /// the button cluster (phones have no Escape key).
    fn frame_touch(c: &mut Client, x: i32, y: i32) {
        let inp = Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse_x: 480,
            mouse_y: 300,
            lmb: false,
            rmb: false,
            lmb_edge: false,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches: vec![Touch { id: 1, x, y, down: true }],
        };
        let mut d = DrawList::default();
        draw_frame(c, &inp, 960, 600, &mut d);
    }

    /// OPT (926,440) is the touch path for Escape: tap opens the options menu,
    /// tap again closes it.
    #[test]
    fn opt_button_toggles_the_options_menu() {
        let mut c = world();
        frame_touch(&mut c, BTN_OPT.0, BTN_OPT.1);
        assert!(c.options_menu, "the OPT touch button opens the options menu");
        frame_touch(&mut c, BTN_OPT.0, BTN_OPT.1);
        assert!(!c.options_menu, "tapping OPT again closes it");
    }

    // -- friends/blocks panel (O / the FRIENDS button) ------------------------------

    /// One finger DOWN at (x, y) in a 960x600 viewport (mouse parked there too,
    /// exactly one panel button fires); everything else untouched.
    fn tap_down(c: &mut Client, x: i32, y: i32) {
        let inp = Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse_x: x,
            mouse_y: y,
            lmb: false,
            rmb: false,
            lmb_edge: false,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches: vec![Touch { id: 0, x, y, down: true }],
        };
        let mut d = DrawList::default();
        draw_frame(c, &inp, 960, 600, &mut d);
    }

    /// The matching finger UP: tap_hit fires on the release contact.
    fn tap_up(c: &mut Client, x: i32, y: i32) {
        let inp = Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse_x: x,
            mouse_y: y,
            lmb: false,
            rmb: false,
            lmb_edge: false,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches: vec![Touch { id: 0, x, y, down: false }],
        };
        let mut d = DrawList::default();
        draw_frame(c, &inp, 960, 600, &mut d);
    }

    fn tap(c: &mut Client, x: i32, y: i32) {
        tap_down(c, x, y);
        tap_up(c, x, y);
    }

    /// O opens the friends/blocks panel; O again closes it.
    #[test]
    fn o_toggles_the_social_panel() {
        let mut c = world();
        let base = Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse_x: 0,
            mouse_y: 0,
            lmb: false,
            rmb: false,
            lmb_edge: false,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches: Vec::new(),
        };
        let mut d = DrawList::default();
        draw_frame(&mut c, &base, 960, 600, &mut d);
        let mut i = Inp { edges: { let mut e = [false; 256]; e[111] = true; e }, ..base };
        draw_frame(&mut c, &i, 960, 600, &mut d);
        assert_eq!(c.panel, 12, "O opens the friends/blocks panel");
    }

    /// FRIENDS (776,304) is the touch path for O: tap toggles the panel.
    #[test]
    fn friends_button_toggles_the_social_panel() {
        let mut c = world();
        tap(&mut c, BTN_FRNDS.0, BTN_FRNDS.1);
        assert_eq!(c.panel, 12, "the FRIENDS touch button opens the panel");
        tap(&mut c, BTN_FRNDS.0, BTN_FRNDS.1);
        assert_eq!(c.panel, 0, "tapping FRIENDS again closes it");
    }

    /// The header BLOCKS button flips the social view between friends and blocks.
    #[test]
    fn social_header_button_flips_the_view() {
        let mut c = world();
        c.panel = 12;
        // BLOCKS button: panel 12 is 400x372 centred; the button sits at the
        // header's right edge (x + w - 118, y + 5, 106x18)
        let bx = 960 / 2 - 200 + 400 - 118 + 40;
        let by = 600 / 2 - 186 + 14;
        tap(&mut c, bx, by);
        assert_eq!(c.social_view, 1, "BLOCKS shows the block list");
        tap(&mut c, bx, by);
        assert_eq!(c.social_view, 0, "tapping it again returns to friends");
    }

    /// CHAT on a friend row opens the chat panel on PRIVATE aimed at them —
    /// online friends aim at their character name.
    #[test]
    fn social_chat_button_opens_a_private_message() {
        let mut c = world();
        c.panel = 12;
        c.friends.push(CFriend { account: "bob".into(), online: true, char_name: "bobby".into() });
        // first friend row: yy starts at y+30, header +18, input row +26,
        // button at yy-4
        let bx = 960 / 2 - 200 + 400 - 192 + 29;
        let by = 600 / 2 - 186 + 30 + 18 + 26 - 4 + 9;
        tap(&mut c, bx, by);
        assert_eq!(c.chat_chan, lf_net::CHAT_PRIVATE);
        assert_eq!(c.chat_target, "bobby");
        assert_eq!(c.panel, 4, "CHAT opens the chat panel");
    }

    /// The friends view owns a text entry: typed characters fill the
    /// add-friend field, ENTER sends M_FRIEND_ADD_NAME with the name, Escape
    /// closes the panel.
    #[test]
    fn social_panel_adds_a_friend_by_typed_name() {
        let mut c = world();
        c.panel = 12;
        let mut d = DrawList::default();
        // typing fills the field
        let i1 = Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse_x: 0,
            mouse_y: 0,
            lmb: false,
            rmb: false,
            lmb_edge: false,
            rmb_edge: false,
            chars: vec!['b', 'o', 'b'],
            backspace: false,
            touches: Vec::new(),
        };
        draw_frame(&mut c, &i1, 960, 600, &mut d);
        assert_eq!(c.social_buf, "bob", "the friends view owns the text entry");
        // ENTER sends the typed name as M_FRIEND_ADD_NAME
        let i2 = Inp { edges: { let mut e = [false; 256]; e[13] = true; e }, chars: Vec::new(), ..i1 };
        draw_frame(&mut c, &i2, 960, 600, &mut d);
        assert_eq!(c.social_buf, "", "ENTER clears the field");
        let f = sent(&c);
        assert!(
            f.iter().any(|(id, p)| *id == lf_net::M_FRIEND_ADD_NAME && p.starts_with(b"bob")),
            "ENTER must send M_FRIEND_ADD_NAME with the name, got {f:?}"
        );
        // Escape closes the panel
        let i3 = Inp { edges: { let mut e = [false; 256]; e[K_ESCAPE as usize] = true; e }, chars: Vec::new(), ..i2 };
        draw_frame(&mut c, &i3, 960, 600, &mut d);
        assert_eq!(c.panel, 0, "Escape closes the friends panel");
    }
}

#[cfg(test)]
mod aggro_bar_tests {
    use super::*;
    use crate::client::{CPlayer, CMonster};
    use lf_core::Op;

    fn world_frame(c: &mut Client) -> DrawList<'_> {
        let inp = Inp {
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse_x: 0,
            mouse_y: 0,
            lmb: false,
            rmb: false,
            lmb_edge: false,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches: Vec::new(),
        };
        let mut d = DrawList::default();
        draw_frame(c, &inp, 960, 600, &mut d);
        d
    }

    /// the fill-rect color of a bar at (x, y) with the given width — half-HP
    /// entities fill half the track, so the bg rect never matches
    fn bar_color(d: &DrawList, x: i32, y: i32, w: i32) -> Option<u32> {
        d.ops.iter().find_map(|op| match op {
            Op::Rect { x: rx, y: ry, w: rw, c, .. } if *rx == x && *ry == y && *rw == w => Some(*c),
            _ => None,
        })
    }

    fn rider(c: &mut Client) {
        c.me = 7;
        c.players.push(CPlayer {
            id: 7, name: "hero".into(), cls: 0, zone: 0, level: 1, x: 0.0, y: 0.0,
            hp: 0.5, maxhp: 1.0, mp: 1.0, maxmp: 1.0, gold: 0, xp: 0, facing: 0.0,
            dead: false, bot: false, gm: false, combo: false, target: 0, max_ench: 0,
            mount: 0, running: false, anim: 0,
            ab_cd: [0.0; 3], party: 0,
        });
    }

    fn bot(c: &mut Client, id: u32, x: f32, target: u32) {
        c.players.push(CPlayer {
            id, name: "bot".into(), cls: 0, zone: 0, level: 1, x, y: 0.0,
            hp: 0.5, maxhp: 1.0, mp: 1.0, maxmp: 1.0, gold: 0, xp: 0, facing: 0.0,
            dead: false, bot: true, gm: false, combo: false, target, max_ench: 0,
            mount: 0, running: false, anim: 0,
            ab_cd: [0.0; 3], party: 0,
        });
    }

    /// the bar color is the aggro state: a bot's bar is blue while peaceful,
    /// red while it fights a player foe (p.target); real players stay green
    #[test]
    fn bot_bar_is_blue_peaceful_and_red_fighting() {
        let mut c = Client::default();
        c.scene = Scene::World;
        c.map_w = 64; // the world view early-returns on an unloaded map
        c.map_h = 64;
        rider(&mut c); // (0,0) — green bar
        bot(&mut c, 8, 1.0, 0); // (1,0) — blue bar (peaceful)
        bot(&mut c, 9, 2.0, 7); // (2,0) — red bar (fighting a foe)
        let d = world_frame(&mut c);
        // screen: sx = x*16 + 480, sy = 300; bar y = sy-16 = 284; fill w = 9 (hp 0.5)
        assert_eq!(bar_color(&d, 480 - 9, 284, 9), Some(rgba(90, 200, 90, 255)), "real players stay green");
        assert_eq!(bar_color(&d, 1 * 16 + 480 - 9, 284, 9), Some(rgba(70, 140, 230, 255)), "a peaceful bot is blue");
        assert_eq!(bar_color(&d, 2 * 16 + 480 - 9, 284, 9), Some(rgba(210, 50, 50, 255)), "a fighting bot is red");
    }

    /// monster bars: red once it has a target (aggroed, or fighting back
    /// after being hit); blue while it wanders idle
    #[test]
    fn monster_bar_is_red_when_aggroed_and_blue_when_idle() {
        let mut c = Client::default();
        c.scene = Scene::World;
        c.map_w = 64; // the world view early-returns on an unloaded map
        c.map_h = 64;
        c.monsters.push(CMonster {
            id: 3, key: "slime".into(), zone: 0, x: 1.0, y: 0.0,
            hp: 0.5, maxhp: 1.0, level: 1, size: 0.55,
            boss: false, enraged: false, ranged: false, humanoid: false, target: 0,
        });
        c.monsters.push(CMonster {
            id: 4, key: "slime".into(), zone: 0, x: 2.0, y: 0.0,
            hp: 0.5, maxhp: 1.0, level: 1, size: 0.55,
            boss: false, enraged: false, ranged: false, humanoid: false, target: 7,
        });
        let d = world_frame(&mut c);
        // slime r = 4 + 0.55*3.5 = 5.925 → bar_y = sy - 5 - 8 = 287; fill w = 8
        assert_eq!(bar_color(&d, 1 * 16 + 480 - 8, 287, 8), Some(rgba(70, 140, 230, 255)), "an idle monster is blue");
        assert_eq!(bar_color(&d, 2 * 16 + 480 - 8, 287, 8), Some(rgba(210, 50, 50, 255)), "an aggroed monster is red");
    }
}
