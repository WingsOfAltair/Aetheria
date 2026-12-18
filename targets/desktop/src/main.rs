//! ============================================================================
//! AETHERIA — Windows desktop target
//! Native Win32 window, keyboard/mouse input, software-rendered 960x600 frame
//! blitted via StretchDIBits, WebSocket client auto-connecting to :1337.
//! Std-only: zero external crates.
//! ============================================================================
#![allow(non_snake_case, non_camel_case_types)]

mod ws_client;

use std::ffi::CString;
use std::os::raw::{c_int, c_void};
use std::time::{Duration, Instant};

use lf_core::{DrawList, Font, ImageStore, rasterize};
use lf_game::client::Client;
use lf_game::client_draw::{draw_frame, Inp, Touch, K_DOWN, K_ESCAPE, K_F9, K_LEFT, K_RIGHT, K_UP};

use ws_client::Ws;

// ---------------------------------------------------------------------------
// Win32 FFI
// ---------------------------------------------------------------------------
mod win {
    use super::*;

    pub type HWND = *mut c_void;
    pub type HINSTANCE = *mut c_void;
    pub type HDC = *mut c_void;
    pub type WPARAM = usize;
    pub type LPARAM = isize;
    pub type LRESULT = isize;
    pub type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

    #[repr(C)]
    pub struct POINT { pub x: i32, pub y: i32 }
    #[repr(C)]
    pub struct RECT { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }
    #[repr(C)]
    pub struct MSG { pub hwnd: HWND, pub message: u32, pub wParam: WPARAM, pub lParam: LPARAM, pub time: u32, pub pt: POINT }
    #[repr(C)]
    pub struct WNDCLASSEX {
        pub cbSize: u32, pub style: u32, pub lpfnWndProc: WNDPROC,
        pub cbClsExtra: c_int, pub cbWndExtra: c_int, pub hInstance: HINSTANCE,
        pub hIcon: *mut c_void, pub hCursor: *mut c_void, pub hbrBackground: *mut c_void,
        pub lpszMenuName: *const i8, pub lpszClassName: *const i8, pub hIconSm: *mut c_void,
    }
    #[repr(C)]
    pub struct BITMAPINFOHEADER {
        pub biSize: u32, pub biWidth: i32, pub biHeight: i32,
        pub biPlanes: u16, pub biBitCount: u16, pub biCompression: u32,
        pub biSizeImage: u32, pub biXPelsPerMeter: i32, pub biYPelsPerMeter: i32,
        pub biClrUsed: u32, pub biClrImportant: u32,
    }
    #[repr(C)]
    pub struct BITMAPINFO { pub bmiHeader: BITMAPINFOHEADER, pub bmiColors: [u32; 1] }

    /// WM_TOUCH contact record (winuser.h tagTOUCHINPUT). x/y are 1/100
    /// physical device px; dwFlags low bits: MOVE 0x1, DOWN 0x2, UP 0x4,
    /// INRANGE 0x8, PALM 0x80.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct TouchInput {
        pub x: i32,
        pub y: i32,
        pub id_touch: u32,
        pub h_source: *mut c_void,
        pub dw_flags: u32,
        pub dw_mask: u32,
        pub dw_time: u32,
        pub dw_extra: u32,
    }

    #[link(name = "user32")]
    #[link(name = "gdi32")]
    extern "system" {
        pub fn GetModuleHandleA(lp: *const i8) -> HINSTANCE;
        pub fn RegisterClassExA(wc: *const WNDCLASSEX) -> u16;
        pub fn CreateWindowExA(ex: u32, cls: *const i8, name: *const i8, style: u32, x: c_int, y: c_int, w: c_int, h: c_int, parent: HWND, menu: *mut c_void, inst: HINSTANCE, param: *mut c_void) -> HWND;
        pub fn ShowWindow(hwnd: HWND, cmd: c_int) -> i32;
        pub fn UpdateWindow(hwnd: HWND) -> i32;
        pub fn GetMessageA(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> i32;
        pub fn PeekMessageA(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, rm: u32) -> i32;
        pub fn TranslateMessage(msg: *const MSG) -> i32;
        pub fn DispatchMessageA(msg: *const MSG) -> LRESULT;
        pub fn DefWindowProcA(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT;
        pub fn DestroyWindow(hwnd: HWND) -> i32;
        pub fn PostQuitMessage(code: c_int);
        pub fn GetClientRect(hwnd: HWND, r: *mut RECT) -> i32;
        pub fn AdjustWindowRectEx(r: *mut RECT, style: u32, menu: c_int, ex: u32) -> i32;
        pub fn GetDC(hwnd: HWND) -> HDC;
        pub fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
        pub fn StretchDIBits(hdc: HDC, x: c_int, y: c_int, w: c_int, h: c_int, sx: c_int, sy: c_int, sw: c_int, sh: c_int, bits: *const c_void, info: *const BITMAPINFO, usage: u32, rop: u32) -> c_int;
        pub fn GetLastError() -> u32;
        pub fn CreateSolidBrush(rgb: u32) -> *mut c_void;
        pub fn RegisterTouchWindow(hwnd: HWND, flags: u32) -> i32;
        pub fn GetTouchInputInfo(h: *mut c_void, c_inputs: u32, p: *mut TouchInput, c_size: i32) -> i32;
        pub fn CloseTouchInputHandle(h: *mut c_void) -> i32;
        pub fn GetWindowRect(hwnd: HWND, r: *mut RECT) -> i32;
        pub fn GetDpiForWindow(hwnd: HWND) -> u32;
        pub fn GetDpiForSystem() -> u32;
    }

    pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF0000;
    pub const SW_SHOW: c_int = 5;
    pub const WM_DESTROY: u32 = 0x0002;
    pub const WM_KEYDOWN: u32 = 0x0100;
    pub const WM_KEYUP: u32 = 0x0101;
    pub const WM_CHAR: u32 = 0x0102;
    pub const WM_LBUTTONDOWN: u32 = 0x0201;
    pub const WM_LBUTTONUP: u32 = 0x0202;
    pub const WM_RBUTTONDOWN: u32 = 0x0204;
    pub const WM_RBUTTONUP: u32 = 0x0205;
    pub const WM_MOUSEMOVE: u32 = 0x0200;
    pub const WM_TOUCH: u32 = 0x0240;
    pub const DIB_RGB_COLORS: u32 = 0;
    pub const SRCCOPY: u32 = 0x00CC0020;
    pub const PM_REMOVE: u32 = 1;
    pub const WM_QUIT: u32 = 0x0012;
}
use win::*;

// ---------------------------------------------------------------------------
// App state (leaked; WndProc reaches it through a static pointer)
// ---------------------------------------------------------------------------
const VW: i32 = 960;
const VH: i32 = 600;

struct App {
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
    ws: Option<Ws>,
    ws_err: String,
    next_reconnect: Instant,
    font: Font,
    images: ImageStore,
    running: bool,
    frame_count: u32,
}

static mut APP_PTR: *mut c_void = std::ptr::null_mut();

unsafe fn app() -> &'static mut App {
    &mut *(APP_PTR as *mut App)
}

/// Client-area pixel coordinates (lParam of a mouse message) -> virtual
/// 960x600 frame coordinates. The window is created so the client area is
/// exactly VWxVH, but it stays resizable and the frame is DPI-virtualized, so
/// the blit stretches whatever the client area is; hit tests must map through
/// the same ratio or buttons register clicks offset from where they are drawn.
fn mouse_from_lparam(hwnd: HWND, l: LPARAM) -> (i32, i32) {
    let mx = (l as i16) as i32;
    let my = ((l >> 16) as i16) as i32;
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(hwnd, &mut r); }
    let cw = (r.right - r.left).max(1) as i64;
    let ch = (r.bottom - r.top).max(1) as i64;
    let vx = (mx as i64 * VW as i64 / cw) as i32;
    let vy = (my as i64 * VH as i64 / ch) as i32;
    (vx, vy)
}

/// VK code -> our key code
fn vk_map(vk: u32) -> Option<u32> {
    match vk {
        0x41 => Some(97), // A
        0x44 => Some(100), // D
        0x46 => Some(102), // F
        0x47 => Some(103), // G
        0x48 => Some(104), // H
        0x49 => Some(105), // I
        0x51 => Some(113), // Q
        0x52 => Some(114), // R
        0x53 => Some(115), // S
        0x54 => Some(116), // T
        0x59 => Some(121), // Y
        0x50 => Some(112), // P (party panel)
        0x4F => Some(111), // O (friends/blocks panel)
        0x43 => Some(99), // C (craft panel)
        0x42 => Some(98), // B (build panel)
        0x4C => Some(108), // L (loot sweep)
        0x57 => Some(119), // W (walk forward)
        0x4D => Some(109), // M (ride/dismount cycle)
        0x10 => Some(16), // SHIFT (run toggle)
        0x31 => Some(49), // 1
        0x32 => Some(50), // 2
        0x33 => Some(51), // 3
        0x26 => Some(K_UP),
        0x28 => Some(K_DOWN),
        0x25 => Some(K_LEFT),
        0x27 => Some(K_RIGHT),
        0x7E => Some(K_F9),
        0x09 => Some(9), // TAB (login screen field cycle)
        0x0D => Some(13),
        0x1B => Some(K_ESCAPE),
        _ => None,
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let a = app();
    match msg {
        WM_KEYDOWN => {
            if let Some(k) = vk_map(w as u32) {
                if (k as usize) < 256 {
                    // WM_KEYDOWN auto-repeat must NOT re-latch the edge, or
                    // holding ENTER on the title re-sends HELLO every frame.
                    if !a.keys[k as usize] {
                        a.edges[k as usize] = true; // latch: fast pairs
                    }
                    a.keys[k as usize] = true;
                }
            }
            0
        }
        WM_KEYUP => {
            if let Some(k) = vk_map(w as u32) {
                if (k as usize) < 256 {
                    a.keys[k as usize] = false;
                }
            }
            0
        }
        WM_CHAR => {
            let ch = w as u32;
            if ch == 8 {
                a.backspace = true;
            } else if (32..127).contains(&ch) {
                a.chars.push(ch as u8 as char);
            }
            0
        }
        WM_MOUSEMOVE => {
            a.mouse = mouse_from_lparam(hwnd, l);
            0
        }
        WM_LBUTTONDOWN => {
            // touch echo: a WM_TOUCH contact already holds lmb and Windows
            // synthesizes this mouse message right after — latch the edge only
            // when the button is genuinely new, or every tap double-fires
            if !a.lmb {
                a.lmb_edge = true;
            }
            a.lmb = true;
            a.mouse = mouse_from_lparam(hwnd, l);
            0
        }
        WM_LBUTTONUP => {
            a.lmb = false;
            0
        }
        WM_RBUTTONDOWN => {
            if !a.rmb {
                a.rmb_edge = true;
            }
            a.rmb = true;
            a.mouse = mouse_from_lparam(hwnd, l);
            0
        }
        WM_RBUTTONUP => {
            a.rmb = false;
            0
        }
        WM_TOUCH => {
            // wParam low word = contact count; lParam = touch-input handle.
            // Coords are 1/100 physical px. The window is DPI-unaware, so
            // GetWindowRect reports virtualized px — divide by the DPI scale,
            // subtract the window origin, and map the client rect into the
            // 960x600 logical viewport (same stretch the blit uses).
            let n = ((w & 0xFFFF) as usize).min(64);
            if n > 0 {
                let mut dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
                if dpi <= 0.0 {
                    dpi = unsafe { GetDpiForSystem() } as f32;
                }
                let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
                let mut wr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                let mut cr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                unsafe { GetWindowRect(hwnd, &mut wr); GetClientRect(hwnd, &mut cr) };
                let cw = (cr.right - cr.left).max(1) as f32;
                let ch = (cr.bottom - cr.top).max(1) as f32;
                let mut inputs = vec![TouchInput {
                    x: 0, y: 0, id_touch: 0, h_source: std::ptr::null_mut(),
                    dw_flags: 0, dw_mask: 0, dw_time: 0, dw_extra: 0,
                }; n];
                let ok = unsafe {
                    GetTouchInputInfo(
                        l as *mut std::ffi::c_void,
                        n as u32,
                        inputs.as_mut_ptr(),
                        std::mem::size_of::<TouchInput>() as i32,
                    )
                };
                if ok != 0 {
                    for ti in inputs.iter() {
                        if ti.dw_flags & 0x0080 != 0 {
                            continue; // TOUCHEVENTF_PALM: palm rejection, not a touch
                        }
                        let vx = ((ti.x as f32 / 100.0 / scale) - wr.left as f32) * (VW as f32 / cw);
                        let vy = ((ti.y as f32 / 100.0 / scale) - wr.top as f32) * (VH as f32 / ch);
                        let vx = vx as i32;
                        let vy = vy as i32;
                        let down = ti.dw_flags & 0x0002 != 0; // TOUCHEVENTF_DOWN
                        let up = ti.dw_flags & 0x0004 != 0; // TOUCHEVENTF_UP
                        if up {
                            a.touches.retain(|t| t.id != ti.id_touch);
                            if a.touches.is_empty() {
                                a.lmb = false;
                            }
                        } else {
                            match a.touches.iter_mut().find(|t| t.id == ti.id_touch) {
                                Some(t) => {
                                    t.x = vx;
                                    t.y = vy;
                                }
                                // new contact: latch down for this frame so
                                // the button hit tests fire per finger
                                None => a.touches.push(Touch { id: ti.id_touch, x: vx, y: vy, down }),
                            }
                            a.lmb = true;
                            if down {
                                a.lmb_edge = true;
                            }
                        }
                        a.mouse = (vx, vy);
                    }
                }
                unsafe { CloseTouchInputHandle(l as *mut std::ffi::c_void) };
            }
            0
        }
        WM_DESTROY => {
            a.running = false;
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcA(hwnd, msg, w, l),
    }
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------
fn main() {
    let app_box = Box::new(App {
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
        ws: None,
        ws_err: String::new(),
        next_reconnect: Instant::now(),
        font: Font::new(),
        images: ImageStore::new(),
        running: true,
        frame_count: 0,
    });
    let app_ptr = Box::into_raw(app_box) as *mut c_void;
    unsafe {
        APP_PTR = app_ptr;
    }

    unsafe {
        let inst = GetModuleHandleA(std::ptr::null());
        let bg_brush = CreateSolidBrush(0x00160C0Au32); // dark navy, 0x00BBGGRR
        let cls_name = CString::new("AetheriaWindow").unwrap();
        let win_name = CString::new("Aetheria - Lumenforge Engine").unwrap();
        let mut wc = WNDCLASSEX {
            cbSize: std::mem::size_of::<WNDCLASSEX>() as u32,
            style: 0,
            lpfnWndProc: wndproc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: bg_brush,
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls_name.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        let atom = RegisterClassExA(&wc);
        if atom == 0 {
            eprintln!(
                "RegisterClassA failed: error {} (inst={:?} cbSize={} cls={:?})",
                GetLastError(),
                inst as usize,
                wc.cbSize,
                cls_name.to_str().unwrap_or("?")
            );
            return;
        }
        // Size the window so the CLIENT area is exactly VWxVH (the old
        // hard-coded +16/+88 guess did not match the real frame metrics, so
        // the blit stretched and hit tests saw raw client pixels).
        let mut wr = RECT { left: 0, top: 0, right: VW, bottom: VH };
        AdjustWindowRectEx(&mut wr, WS_OVERLAPPEDWINDOW, 0, 0);
        let win_w = wr.right - wr.left;
        let win_h = wr.bottom - wr.top;
        let hwnd = CreateWindowExA(
            0, cls_name.as_ptr(), win_name.as_ptr(), WS_OVERLAPPEDWINDOW,
            240, 60, win_w, win_h,
            std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            eprintln!("CreateWindowExA failed: error {}", GetLastError());
            return;
        }
        // touch: register for WM_TOUCH (without it the window gets
        // WM_GESTURE instead); TWF_FINETOUCH = non-coalesced contacts
        unsafe { RegisterTouchWindow(hwnd, 1) };
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let mut msg = MSG { hwnd: std::ptr::null_mut(), message: 0, wParam: 0, lParam: 0, time: 0, pt: POINT { x: 0, y: 0 } };
        let mut bitinfo = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: VW,
                biHeight: -VH,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [0u32; 1],
        };

        let mut last = Instant::now();
        let mut net_buf: Vec<u8> = Vec::new();
        let mut quit = false;

        while !quit && unsafe { app() }.running {
            // messages (non-blocking drain so the render loop runs freely)
            while PeekMessageA(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) == 1 {
                if msg.message == WM_QUIT {
                    quit = true;
                }
                TranslateMessage(&msg);
                DispatchMessageA(&msg);
            }
            if quit || !unsafe { app() }.running {
                break;
            }

            let a = unsafe { app() };

            // ---- network: auto (re)connect ----
            // while kicked, hold off: the kick screen is dismissed by the
            // user (ENTER/click) and leads to the title screen; reconnecting
            // behind it would race a deliberate re-join.
            if a.ws.is_none() && a.client.kicked.is_empty() && Instant::now() >= a.next_reconnect {
                match Ws::connect("127.0.0.1", 1337) {
                    Ok(ws) => {
                        a.ws = Some(ws);
                        a.ws_err.clear();
                        // Socket opened (boot + every reconnect): the
                        // per-scene first send — off the login gate with a
                        // live account session, re-sign in first so the
                        // selection screen lists this account's characters
                        // (the kick/drop unbound the account server-side).
                        a.client.send_socket_open();
                    }
                    Err(e) => {
                        a.ws_err = e;
                        a.next_reconnect = Instant::now() + Duration::from_secs(1);
                    }
                }
            }
            if let Some(ws) = a.ws.as_mut() {
                let pump_res = ws.pump(&mut net_buf);
                // Feed whatever arrived even as the socket closes: the
                // server's kick frame and its FIN usually land in one read
                // batch (the writer flushes the frame, then shuts the socket
                // down), and a lost M_KICK means the kicked client never
                // enters the kick state — its session-resume reconnect then
                // silently re-auths and kicks the client that just signed in,
                // and two desktop clients flap the account between them
                // (both disconnect instead of only the older one).
                if !net_buf.is_empty() {
                    a.client.feed(&net_buf);
                    net_buf.clear();
                }
                if pump_res.is_err() || ws.closed {
                    a.ws = None;
                    a.client.connected = false;
                    a.next_reconnect = Instant::now() + Duration::from_secs(1);
                } else {
                    // drain outbound queue
                    while let Some(f) = a.client.tx.first() {
                        match ws.send(f) {
                            Ok(()) => {
                                a.client.tx.remove(0);
                            }
                            Err(_) => break,
                        }
                    }
                    // NOTE: do NOT clear c.kicked here — the kick screen is
                    // drawn by frame() and dismissed by ENTER/click
                }
            }

            // ---- frame ----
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
            a.keys_prev = a.keys;
            a.edges = [false; 256];
            a.lmb_edge = false;
            a.rmb_edge = false;
            a.backspace = false;
            // per-contact tap edges live exactly one frame
            for t in a.touches.iter_mut() {
                t.down = false;
            }

            // options-menu EXIT GAME: finish this frame's blit, then leave
            // the loop — the socket close saves the character server-side
            if a.client.quit {
                a.running = false;
            }

            rasterize(&mut a.fb, VW, VH, &d, &a.font, &a.images);

            // blit to client area
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(hwnd, &mut r);
            let rw = r.right - r.left;
            let rh = r.bottom - r.top;
            if rw > 0 && rh > 0 {
                let hdc = GetDC(hwnd);
                _ = StretchDIBits(
                    hdc, 0, 0, rw as c_int, rh as c_int,
                    0, 0, VW as c_int, VH as c_int,
                    a.fb.as_ptr() as *const c_void, &bitinfo, DIB_RGB_COLORS, SRCCOPY,
                );
                a.frame_count += 1;
                ReleaseDC(hwnd, hdc);
            }

            // pace ~60 fps
            let now = Instant::now();
            let el = now.duration_since(last);
            if el < Duration::from_micros(16_000) {
                std::thread::sleep(Duration::from_micros(16_000 - el.as_micros() as u64));
            }
            last = Instant::now();
        }

        DestroyWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::vk_map;

    #[test]
    fn hotkey_panel_keys_are_mapped() {
        assert_eq!(vk_map(0x50), Some(112)); // P — party panel
        assert_eq!(vk_map(0x4F), Some(111)); // O — friends/blocks panel
        assert_eq!(vk_map(0x43), Some(99)); // C — craft panel
        assert_eq!(vk_map(0x42), Some(98)); // B — build panel
        assert_eq!(vk_map(0x4C), Some(108)); // L — loot sweep
        assert_eq!(vk_map(0x57), Some(119)); // W — walk forward
    }
}
