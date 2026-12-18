//! ============================================================================
//! Aetheria — web target (wasm32-unknown-unknown)
//! Zero-crate WASM glue: plain C-ABI exports, no wasm-bindgen.
//! JS glue (web/dist/aetheria.js) drives: input events, rAF frames,
//! WebSocket I/O (the browser handles RFC 6455 framing for us).
//! ============================================================================

use lf_core::{DrawList, Font, ImageStore, rasterize};
use lf_game::client::Client;
use lf_game::client_draw::draw_frame;
use lf_game::client_draw::{Inp, Touch};
use lf_game::client::Scene;

const VW: i32 = 960;
const VH: i32 = 600;

/// State shared with the JS glue. Leaked once by `a_init`.
struct WApp {
    fb: Vec<u32>,
    keys: [bool; 256],
    keys_prev: [bool; 256],
    edges: [bool; 256],
    mouse: (i32, i32),
    lmb: bool,
    rmb: bool,
    lmb_edge: bool,
    rmb_edge: bool,
    chars: Vec<char>,
    backspace: bool,
    touches: Vec<Touch>,
    client: Client,
    font: Font,
    images: ImageStore,
    /// JS copies inbound WS message bytes here, then calls a_net_receive(len)
    rx_buf: Vec<u8>,
    /// JS copies the character-name bytes here, then calls a_set_name(len)
    up_buf: Vec<u8>,
    /// concatenated outbound protocol frames, drained by JS after a_frame
    out_buf: Vec<u8>,
    ws_open: bool,
    connected_ever: bool,
    frame_count: u32,
    status: String,
}

static mut APP: *mut WApp = std::ptr::null_mut();

unsafe fn app() -> &'static mut WApp {
    &mut *(APP as *mut WApp)
}

// ---------------------------------------------------------------------------
// JS-facing exports
// ---------------------------------------------------------------------------

/// Create the app. Returns 0 on success, 1 if already initialized.
#[no_mangle]
pub extern "C" fn a_init() -> u32 {
    unsafe {
        if !APP.is_null() {
            return 1;
        }
        let mut w = Box::new(WApp {
            fb: vec![0xFF10141Au32; (VW * VH) as usize],
            keys: [false; 256],
            keys_prev: [false; 256],
            edges: [false; 256],
            mouse: (VW / 2, VH / 2),
            lmb: false,
            rmb: false,
            lmb_edge: false,
            rmb_edge: false,
            chars: Vec::new(),
            backspace: false,
            touches: Vec::new(),
            client: Client::new(),
            font: Font::new(),
            images: ImageStore::new(),
            rx_buf: Vec::new(),
            up_buf: vec![0u8; 64],
            out_buf: Vec::new(),
            ws_open: false,
            connected_ever: false,
            frame_count: 0,
            status: String::new(),
        });
        w.rx_buf.reserve(1 << 20);
        w.out_buf.reserve(1 << 20);
        APP = Box::into_raw(w);
        0
    }
}

/// One render + simulation step.
#[no_mangle]
pub extern "C" fn a_frame(_dt_ms: u32) {
    unsafe {
        let a = app();
        // draw_frame drives EVERY scene: handle_input() feeds the name entry
        // (chars -> creation_name_input) and every screen's hit tests run
        // there too. Always feed it.
        let mut d = DrawList::default();
        let inp = Inp {
            keys: a.keys,
            keys_prev: a.keys_prev,
            edges: a.edges,
            mouse_x: a.mouse.0,
            mouse_y: a.mouse.1,
            lmb: a.lmb,
            rmb: a.rmb,
            lmb_edge: a.lmb_edge,
            rmb_edge: a.rmb_edge,
            chars: std::mem::take(&mut a.chars),
            backspace: a.backspace,
            touches: a.touches.clone(),
        };
        draw_frame(&mut a.client, &inp, VW, VH, &mut d);
        // Desktop parity: rasterize EVERY scene. The GDI screens (title,
        // selection, creation, kick) ARE the UI -- they draw into the DIB and
        // the JS blit shows them on the canvas; the old DOM overlay screens
        // are gone, so the canvas consumes the clicks and keys the same way
        // the desktop's WM_ messages do.
        rasterize(&mut a.fb, VW, VH, &d, &a.font, &a.images);

        a.keys_prev = a.keys;
        a.edges = [false; 256];
        a.lmb_edge = false;
        a.rmb_edge = false;
        a.backspace = false;
        // per-contact tap edges live exactly one frame
        for t in a.touches.iter_mut() {
            t.down = false;
        }

        if a.client.connected {
            a.connected_ever = true;
        }
        // kick: keep c.kicked so the in-canvas kick screen is drawn; mirror
        // the reason into the JS status div; clear status once back on title
        if !a.client.kicked.is_empty() {
            a.status = a.client.kicked.clone();
        } else if !a.client.connected && !a.status.is_empty() {
            a.status.clear();
        }
        // drain outbound queue into a stable buffer for JS
        a.out_buf.clear();
        while let Some(f) = a.client.tx.first().cloned() {
            a.out_buf.extend_from_slice(&f);
            a.client.tx.remove(0);
        }
        a.frame_count += 1;
    }
}

// ---- input ----

#[no_mangle]
pub extern "C" fn a_key_down(code: u32) {
    unsafe {
        let a = app();
        if (code as usize) < 256 {
            let k = code as usize;
            // OS key-repeat (browser fires keydown repeatedly while a key
            // is held) must NOT re-latch the edge, or holding ENTER on the
            // title screen re-sends HELLO every frame.
            if !a.keys[k] {
                a.edges[k] = true; // latch: fast keydown/keyup pairs
            }
            a.keys[k] = true;
        }
    }
}

#[no_mangle]
pub extern "C" fn a_key_up(code: u32) {
    unsafe {
        let a = app();
        if (code as usize) < 256 {
            a.keys[code as usize] = false;
        }
    }
}

#[no_mangle]
pub extern "C" fn a_mouse_move(x: i32, y: i32) {
    unsafe {
        app().mouse = (x, y);
    }
}

#[no_mangle]
pub extern "C" fn a_mouse_btn(btn: u32, down: u32) {
    unsafe {
        let a = app();
        if btn == 0 {
            if down != 0 && !a.lmb {
                a.lmb_edge = true;
            }
            a.lmb = down != 0;
        } else {
            if down != 0 && !a.rmb {
                a.rmb_edge = true;
            }
            a.rmb = down != 0;
        }
    }
}

// ---- touch (mobile browsers): one contact id per finger ----

/// Finger down. Mirrors the mouse model: lmb latches + edge, and the contact
/// position becomes mouse_x/y (facing + hit tests). JS calls this from
/// pointerdown (pointerType != "mouse") and suppresses the compatibility
/// mouse events, so the touch path is the only one that fires. The contact
/// latches down=true for exactly one frame (a_frame clears it): button hit
/// tests fire per finger, so the stick finger can hold lmb while another
/// finger taps RUN/RIDE/ATK/keyboard keys.
#[no_mangle]
pub extern "C" fn a_touch_begin(id: u32, x: i32, y: i32) {
    unsafe {
        let a = app();
        a.mouse = (x, y);
        if !a.lmb {
            a.lmb_edge = true;
        }
        a.lmb = true;
        match a.touches.iter_mut().find(|t| t.id == id) {
            Some(t) => {
                t.x = x;
                t.y = y;
                t.down = true;
            }
            None => a.touches.push(Touch { id, x, y, down: true }),
        }
    }
}

/// Finger moved (same contact id).
#[no_mangle]
pub extern "C" fn a_touch_move(id: u32, x: i32, y: i32) {
    unsafe {
        let a = app();
        a.mouse = (x, y);
        if let Some(t) = a.touches.iter_mut().find(|t| t.id == id) {
            t.x = x;
            t.y = y;
        }
    }
}

/// Finger up. lmb releases when the last contact leaves.
#[no_mangle]
pub extern "C" fn a_touch_end(id: u32) {
    unsafe {
        let a = app();
        a.touches.retain(|t| t.id != id);
        if a.touches.is_empty() {
            a.lmb = false;
        }
    }
}

#[no_mangle]
pub extern "C" fn a_char(c: u32) {
    unsafe {
        let a = app();
        if let Some(ch) = char::from_u32(c) {
            a.chars.push(ch);
        }
    }
}

#[no_mangle]
pub extern "C" fn a_backspace() {
    unsafe {
        app().backspace = true;
    }
}

// ---- framebuffer ----

/// Pointer to the RGBA framebuffer (u32 0xAARRGGBB; on little-endian the
/// bytes are B,G,R,A — what a 32bpp BI_RGB DIB wants; aetheria.js's blit
/// swaps R/B into canvas ImageData order). Byte length = a_fb_bytes().
#[no_mangle]
pub extern "C" fn a_fb_ptr() -> u32 {
    unsafe { app().fb.as_ptr() as u32 }
}

#[no_mangle]
pub extern "C" fn a_fb_bytes() -> u32 {
    unsafe { (app().fb.len() * 4) as u32 }
}

// ---- websocket glue ----

/// JS calls this with 1 when the browser socket opens, 0 on close/error.
#[no_mangle]
pub extern "C" fn a_net_set_open(open: u32) {
    unsafe {
        let a = app();
        a.ws_open = open != 0;
        if !a.ws_open {
            a.client.connected = false;
        } else {
            // Socket opened (boot + every reconnect): send_socket_open picks
            // the first send per scene — off the login gate with a live
            // account session it re-signs in first (the kick/drop unbound the
            // account server-side), so the list comes back owner-filtered; on
            // the login screen it requests the list as before (the reply is
            // stored but does NOT flip the scene pre-auth).
            a.client.send_socket_open();
        }
    }
}

/// Stable pointer to the inbound buffer (1 MiB capacity). JS copies the WS
/// message bytes here, then calls a_net_receive(len).
#[no_mangle]
pub extern "C" fn a_net_rx_ptr() -> u32 {
    unsafe { app().rx_buf.as_ptr() as u32 }
}

/// Feed `len` bytes (protocol frames, possibly partial) into the client.
/// JS has already copied the bytes at a_net_rx_ptr(); materialize them into
/// the Vec (len=0 after reserve) before handing to the client, then reset.
#[no_mangle]
pub extern "C" fn a_net_receive(len: u32) {
    unsafe {
        let a = app();
        let n = (len as usize).min(a.rx_buf.capacity());
        a.rx_buf.set_len(n);
        a.client.feed(&a.rx_buf);
        a.rx_buf.set_len(0);
    }
}

/// Pointer to the outbound buffer (concatenated protocol frames produced
/// during a_frame). JS sends a_net_out_len() bytes over the socket.
#[no_mangle]
pub extern "C" fn a_net_out_ptr() -> u32 {
    unsafe { app().out_buf.as_ptr() as u32 }
}

#[no_mangle]
pub extern "C" fn a_net_out_len() -> u32 {
    unsafe { app().out_buf.len() as u32 }
}

/// 1 if the client was kicked (a_status gives the reason).
#[no_mangle]
pub extern "C" fn a_kicked() -> u32 {
    // The kick reason itself — not a.status, the status-div mirror a_frame
    // keeps. onclose can fire in the same task-queue turn as the kick's
    // onmessage, before any a_frame has run, so a stale mirror let a kicked
    // client schedule a reconnect while the kick screen was already up.
    unsafe { !app().client.kicked.is_empty() as u32 }
}

/// 1 once the options menu's EXIT GAME was pressed. The JS glue closes the
/// socket + window; if window.close() is blocked (a tab the script didn't
/// open) the in-canvas exit screen stays up until the tab is closed by hand.
#[no_mangle]
pub extern "C" fn a_quit() -> u32 {
    unsafe { app().client.quit as u32 }
}

/// UTF-8 kick/status string (read a_status_len() bytes).
#[no_mangle]
pub extern "C" fn a_status_ptr() -> u32 {
    unsafe { app().status.as_ptr() as u32 }
}

#[no_mangle]
pub extern "C" fn a_status_len() -> u32 {
    unsafe { app().status.len() as u32 }
}

/// 1 once the client has ever been connected (title-screen hint).
#[no_mangle]
pub extern "C" fn a_connected_ever() -> u32 {
    unsafe { app().connected_ever as u32 }
}

/// Pointer to the upload scratch buffer (64 bytes): the DOM creation screen
/// copies the character name's UTF-8 bytes here, then calls a_set_name(len).
#[no_mangle]
pub extern "C" fn a_up_buf_ptr() -> u32 {
    unsafe { app().up_buf.as_mut_ptr() as u32 }
}

/// Copy `len` bytes from the upload buffer into creation_name_input (the DOM
/// creation screen's name input). Truncated to 25 bytes, the server's name limit.
#[no_mangle]
pub extern "C" fn a_set_name(len: u32) {
    unsafe {
        let a = app();
        let n = (len as usize).min(a.up_buf.len());
        let bytes = &a.up_buf[..n];
        let lossy = String::from_utf8_lossy(bytes);
        let mut seen = 0usize;
        a.client.creation_name_input.clear();
        for ch in lossy.chars() {
            if seen + ch.len_utf8() > 25 {
                break;
            }
            a.client.creation_name_input.push(ch);
            seen += ch.len_utf8();
        }
    }
}

/// Current scene kind for the JS DOM layer:
/// 0 = title, 1 = creation, 2 = selection, 3 = world.
#[no_mangle]
pub extern "C" fn a_scene_kind() -> u32 {
    unsafe { app().client.scene as u32 }
}

/// Switch to character creation screen.
#[no_mangle]
pub extern "C" fn a_scene_to_creation() {
    unsafe {
        app().client.scene = Scene::Creation;
        app().client.char_name.clear();
        app().client.creation_name_input.clear();
        app().client.creation_cls = 0;
        app().client.creation_cls_ui = 0;
        app().client.creation_race = 0;
        // (level, gm, str, dex, con, int, agi, vit, lck) -- level 1, no GM,
        // stats 50: matches the creation screen's default slider values.
        app().client.creation_stats = (1, 0, 50, 50, 50, 50, 50, 50, 50);
    }
}

/// Scene switcher for JS glue: `a_scene(kind)` where kind is
/// 0 = title, 1 = creation, 2 = selection, 3 = world, 4 = login. Mirrors the per-scene
/// exports (incl. their creation/selection resets) so the JS layer can drive
/// the screens without duplicating reset fields.
#[no_mangle]
pub extern "C" fn a_scene(kind: i32) {
    unsafe {
        match kind {
            0 => {
                app().client.scene = Scene::Title;
                app().client.char_name.clear();
                app().client.creation_name_input.clear();
                app().client.creation_cls = 0;
                app().client.creation_cls_ui = 0;
                app().client.creation_race = 0;
                app().client.creation_stats = (1, 0, 50, 50, 50, 50, 50, 50, 50);
                app().client.selection_chars.clear();
                app().client.selection_page = 0;
                app().client.selection_chars_offset = 0;
                app().client.kicked.clear();
            }
            1 => {
                app().client.scene = Scene::Creation;
                app().client.char_name.clear();
                app().client.creation_name_input.clear();
                app().client.creation_cls = 0;
                app().client.creation_cls_ui = 0;
                app().client.creation_race = 0;
                app().client.creation_stats = (1, 0, 50, 50, 50, 50, 50, 50, 50);
            }
            2 => {
                app().client.scene = Scene::Selection;
                app().client.selection_chars_offset = 0;
                app().client.selection_page = 0;
                app().client.selection_chars_per_page = 8;
            }
            4 => {
                let a = app();
                a.client.scene = Scene::Login;
                a.client.account_name.clear();
                a.client.account_pass.clear();
                a.client.account_confirm.clear();
                a.client.login_mode = 0;
                a.client.auth_field = 0;
                a.client.auth_msg.clear();
                a.client.signed_in = false;
                a.client.signed_in_as.clear();
            }
            _ => {
                app().client.scene = Scene::World;
            }
        }
    }
}

/// Switch to the login screen (account gate).
#[no_mangle]
pub extern "C" fn a_scene_to_login() {
    unsafe {
        let a = app();
        a.client.scene = Scene::Login;
        a.client.account_name.clear();
        a.client.account_pass.clear();
        a.client.account_confirm.clear();
        a.client.login_mode = 0;
        a.client.auth_field = 0;
        a.client.auth_msg.clear();
        a.client.signed_in = false;
        a.client.signed_in_as.clear();
    }
}

/// Switch to character selection screen.
#[no_mangle]
pub extern "C" fn a_scene_to_selection() {
    unsafe {
        app().client.scene = Scene::Selection;
        app().client.selection_chars_offset = 0;
        app().client.selection_page = 0;
        app().client.selection_chars_per_page = 8;
    }
}

/// Switch to the world (join the game).
#[no_mangle]
pub extern "C" fn a_scene_to_world() {
    unsafe {
        app().client.scene = Scene::World;
    }
}

/// Switch to the title screen.
#[no_mangle]
pub extern "C" fn a_scene_to_title() {
    unsafe {
        app().client.scene = Scene::Title;
        app().client.char_name.clear();
        app().client.creation_name_input.clear();
        app().client.creation_cls = 0;
        app().client.creation_cls_ui = 0;
        app().client.creation_race = 0;
        // (level, gm, str, dex, con, int, agi, vit, lck) -- level 1, no GM,
        // stats 50: matches the creation screen's default slider values.
        app().client.creation_stats = (1, 0, 50, 50, 50, 50, 50, 50, 50);
        app().client.selection_chars.clear();
        app().client.selection_page = 0;
        app().client.selection_chars_offset = 0;
        app().client.kicked.clear();
    }
}

/// Set the character class (creation).
#[no_mangle]
pub extern "C" fn a_set_char_cls(cls: u32) {
    unsafe {
        app().client.creation_cls = cls;
        app().client.creation_cls_ui = cls;
    }
}

/// Set the character race (creation).
#[no_mangle]
pub extern "C" fn a_set_char_race(race: u32) {
    unsafe {
        app().client.creation_race = race;
    }
}

/// Set the character level (creation).
#[no_mangle]
pub extern "C" fn a_set_char_level(level: u32) {
    unsafe {
        let a = app();
        let mut stats = a.client.creation_stats;
        // slot 0 = level (send_create_char packs level from slot 0)
        stats = (level as u16, stats.1, stats.2, stats.3, stats.4, stats.5, stats.6, stats.7, stats.8);
        a.client.creation_stats = stats;
    }
}

/// Set GM flag (creation).
#[no_mangle]
pub extern "C" fn a_set_char_gm(gm: u32) {
    unsafe {
        let a = app();
        let mut stats = a.client.creation_stats;
        // slot 1 = GM flag (send_create_char packs gm from slot 1)
        stats = (
            stats.0,
            if gm != 0 { 1 } else { 0 },
            stats.2, stats.3, stats.4, stats.5, stats.6, stats.7, stats.8,
        );
        a.client.creation_stats = stats;
    }
}

/// Set a stat slot (creation).
#[no_mangle]
pub extern "C" fn a_set_stat(slot: u32, val: u32) {
    unsafe {
        let a = app();
        let idx = slot as usize;
        if idx < 9 {
            let (s0, s1, s2, s3, s4, s5, s6, s7, s8) = a.client.creation_stats;
            let mut stats = (s0, s1, s2, s3, s4, s5, s6, s7, s8);
            stats = match idx {
                0 => (val as u16, s1, s2, s3, s4, s5, s6, s7, s8),
                1 => (s0, val as u16, s2, s3, s4, s5, s6, s7, s8),
                2 => (s0, s1, val as u16, s3, s4, s5, s6, s7, s8),
                3 => (s0, s1, s2, val as u16, s4, s5, s6, s7, s8),
                4 => (s0, s1, s2, s3, val as u16, s5, s6, s7, s8),
                5 => (s0, s1, s2, s3, s4, val as u16, s6, s7, s8),
                6 => (s0, s1, s2, s3, s4, s5, val as u16, s7, s8),
                7 => (s0, s1, s2, s3, s4, s5, s6, val as u16, s8),
                8 => (s0, s1, s2, s3, s4, s5, s6, s7, val as u16),
                _ => panic!("invalid slot"),
            };
            a.client.creation_stats = stats;
        }
    }
}

/// Confirm character creation (send to server).
#[no_mangle]
pub extern "C" fn a_confirm_creation() {
    unsafe {
        app().client.confirm_creation();
    }
}

/// Cancel character creation (go back to title).
#[no_mangle]
pub extern "C" fn a_cancel_creation() {
    unsafe {
        app().client.cancel_creation();
    }
}

/// Confirm character selection (send to server).
#[no_mangle]
pub extern "C" fn a_confirm_selection() {
    unsafe {
        app().client.confirm_selection();
    }
}

/// Next page of character selection.
#[no_mangle]
pub extern "C" fn a_selection_next_page() {
    unsafe {
        let a = app();
        let pages = ((a.client.selection_chars.len() + a.client.selection_chars_per_page as usize - 1) / a.client.selection_chars_per_page as usize) as u32;
        if pages > 0 {
            a.client.selection_page = (a.client.selection_page + 1) % pages;
        }
        a.client.selection_chars_offset = (a.client.selection_page * a.client.selection_chars_per_page) as u32;
    }
}

/// Previous page of character selection.
#[no_mangle]
pub extern "C" fn a_selection_prev_page() {
    unsafe {
        let a = app();
        let pages = ((a.client.selection_chars.len() + a.client.selection_chars_per_page as usize - 1) / a.client.selection_chars_per_page as usize) as u32;
        if pages > 0 {
            a.client.selection_page = (a.client.selection_page.saturating_sub(1)) % pages;
        }
        a.client.selection_chars_offset = (a.client.selection_page * a.client.selection_chars_per_page) as u32;
    }
}

/// Select a character from the selection list.
#[no_mangle]
pub extern "C" fn a_selection_select(idx: u32) {
    unsafe {
        let a = app();
        // Remember the pick: confirm_selection joins THIS character (JS sends
        // 0xFFFFFFFF when a page changes, which no-ops until a card is clicked).
        a.client.selection_sel = idx;
        // The DOM list passes the GLOBAL index of the character (absolute row
        // across all pages), not a page-relative one.
        let global_idx = idx as usize;
        if global_idx < a.client.selection_chars.len() {
            let c = &a.client.selection_chars[global_idx];
            a.client.creation_name_input = c.name.clone();
            a.client.creation_cls = c.cls;
            a.client.creation_cls_ui = c.cls;
            a.client.creation_race = c.race;
            // The list frame carries level/GM in dedicated fields and zeroes
            // the stat block, so fold level/GM into slots 0/1 (what
            // send_create_char packs) and keep the stat slots.
            a.client.creation_stats = (
                c.level as u16, c.gm as u16,
                c.stats.2, c.stats.3, c.stats.4, c.stats.5,
                c.stats.6, c.stats.7, c.stats.8,
            );
        }
    }
}

/// Request the saved-character list from the server (M_CREA_SEL -> M_CREA_LIST).
/// The selection screen calls this after switching scenes so the DOM can render
/// the cards; the reply lands in selection_chars.
#[no_mangle]
pub extern "C" fn a_request_chars() {
    unsafe {
        app().client.send_select_chars();
    }
}
/// Delete the picked saved character (selection screen Delete button). The
/// server drops it from all five tables and replies M_CREA_LIST, so the card
/// list refreshes without a second request.
#[no_mangle]
pub extern "C" fn a_delete_selected_char() {
    unsafe {
        app().client.delete_selected_char();
    }
}
/// Selection-screen state for the DOM character list.
#[no_mangle]
pub extern "C" fn a_selection_chars_offset() -> u32 {
    unsafe { app().client.selection_chars_offset }
}

#[no_mangle]
pub extern "C" fn a_selection_chars_per_page() -> u32 {
    unsafe { app().client.selection_chars_per_page }
}

#[no_mangle]
pub extern "C" fn a_selection_chars_count() -> u32 {
    unsafe { app().client.selection_chars.len() as u32 }
}

#[no_mangle]
pub extern "C" fn a_selection_page() -> u32 {
    unsafe { app().client.selection_page }
}

/// Name bytes of the character at global index `idx` (pointer + length).
#[no_mangle]
pub extern "C" fn a_selection_char_name_ptr(idx: u32) -> *const u8 {
    unsafe {
        let a = app();
        let i = idx as usize;
        if i < a.client.selection_chars.len() {
            a.client.selection_chars[i].name.as_ptr()
        } else {
            std::ptr::null()
        }
    }
}

#[no_mangle]
pub extern "C" fn a_selection_char_name_len(idx: u32) -> u32 {
    unsafe {
        let a = app();
        let i = idx as usize;
        if i < a.client.selection_chars.len() {
            a.client.selection_chars[i].name.len() as u32
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn a_selection_char_cls(idx: u32) -> u32 {
    unsafe {
        let a = app();
        let i = idx as usize;
        if i < a.client.selection_chars.len() {
            a.client.selection_chars[i].cls
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn a_selection_char_race(idx: u32) -> u32 {
    unsafe {
        let a = app();
        let i = idx as usize;
        if i < a.client.selection_chars.len() {
            a.client.selection_chars[i].race
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn a_selection_char_level(idx: u32) -> u32 {
    unsafe {
        let a = app();
        let i = idx as usize;
        if i < a.client.selection_chars.len() {
            a.client.selection_chars[i].level as u32
        } else {
            0
        }
    }
}

/// Clear the character name input.
#[no_mangle]
pub extern "C" fn a_clear_char_name() {
    unsafe {
        app().client.char_name.clear();
        app().client.creation_name_input.clear();
    }
}

/// Clear all character creation data and go back to title.
#[no_mangle]
pub extern "C" fn a_clear_creation() {
    unsafe {
        app().client.cancel_creation();
    }
}
