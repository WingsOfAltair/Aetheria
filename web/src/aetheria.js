// ============================================================================
// Aetheria web client — zero-dependency glue for aetheria.wasm
// Drives: rAF loop, canvas blit, keyboard/mouse input, WebSocket I/O.
//
// Desktop parity: EVERY screen (title / selection / creation / kick) is drawn
// in-canvas by the shared renderer (game/src/client_draw.rs) and blitted to
// the framebuffer — the old DOM overlay screens are gone. The canvas consumes
// the clicks and keys exactly like the desktop's WM_ messages: the wasm hit
// tests (buttons, cards, chips) do the rest. The browser's native WebSocket
// handles RFC 6455 framing/masking; the wasm side only sees protocol frames
// ([u16 id][u16 len][payload]).
// ============================================================================
"use strict";

const W = 960;
const H = 600;
const canvas = document.getElementById("canvas");
const ctx = canvas.getContext("2d", { alpha: false });
const game = document.getElementById("game");
// The status line was removed from the page (the game now fills the whole
// view); setStatus stays null-safe so every call site keeps working.
const statusEl = document.getElementById("status");

let E = null;          // wasm exports
let mem = null;        // WebAssembly.Memory
let lastTs = 0;

// ---- key mapping (mirrors the desktop vk_map) ----
const KEY_MAP = {
  KeyW: 119, KeyA: 97, KeyS: 115, KeyD: 100,
  KeyB: 98, KeyC: 99, KeyF: 102, KeyG: 103, KeyH: 104, KeyI: 105, KeyL: 108,
  KeyQ: 113, KeyR: 114, KeyT: 116, KeyY: 121, KeyM: 109, KeyP: 112,
  ShiftLeft: 16, ShiftRight: 16,
  Digit1: 49, Digit2: 50, Digit3: 51,
  ArrowUp: 200, ArrowDown: 201, ArrowLeft: 202, ArrowRight: 203,
  F9: 204, Escape: 27, Enter: 13, Tab: 9,
};

window.addEventListener("keydown", (e) => {
  if (!E) return;
  e.preventDefault();
  const code = KEY_MAP[e.code];
  if (code !== undefined) E.a_key_down(code);
  if (e.code === "Backspace") E.a_backspace();
  // printable characters (name/chat entry)
  if (e.key.length === 1) E.a_char(e.key.codePointAt(0));
}, { passive: false });

window.addEventListener("keyup", (e) => {
  if (!E) return;
  // Always release — a keyup may land on a form control whose keydown was
  // skipped; clearing a key that was never pressed is harmless.
  const code = KEY_MAP[e.code];
  if (code !== undefined) E.a_key_up(code);
});

// ---- mouse (scale to the 960x600 logical space) ----
function mousePos(e) {
  const r = canvas.getBoundingClientRect();
  return [
    Math.floor((e.clientX - r.left) * (W / r.width)),
    Math.floor((e.clientY - r.top) * (H / r.height)),
  ];
}
// Mouse events attach to #game (the wrapper) so the whole frame tracks the
// cursor; every scene consumes clicks — the GDI screens' buttons/cards/chips
// hit test through the same lmb edge the desktop's WM_LBUTTONDOWN sets.
game.addEventListener("mousemove", (e) => {
  if (!E) return;
  const [x, y] = mousePos(e);
  E.a_mouse_move(x, y);
});
game.addEventListener("mousedown", (e) => {
  if (!E) return;
  if (e.target === canvas) e.preventDefault();
  const [x, y] = mousePos(e);
  E.a_mouse_move(x, y);
  E.a_mouse_btn(e.button === 2 ? 1 : 0, 1);
}, { passive: false });
window.addEventListener("mouseup", (e) => {
  if (!E) return;
  E.a_mouse_btn(e.button === 2 ? 1 : 0, 0);
});
game.addEventListener("contextmenu", (e) => e.preventDefault());

// ---- touch (mobile browsers + touchscreens) ----
// Pointer events with one contact id per finger. Mouse/pen keep the classic
// mouse path above; touch contacts go through a_touch_* so multi-finger sticks
// and the on-screen buttons work. preventDefault suppresses the synthetic
// compatibility mouse events + page scroll/zoom; pointer capture keeps moves
// flowing when a finger slides off the canvas.
const activeTouches = new Set();
game.addEventListener("pointerdown", (e) => {
  if (!E || e.pointerType === "mouse") return;
  e.preventDefault();
  const [x, y] = mousePos(e);
  activeTouches.add(e.pointerId);
  try { game.setPointerCapture(e.pointerId); } catch (_) {}
  E.a_touch_begin(e.pointerId, x, y);
}, { passive: false });
window.addEventListener("pointermove", (e) => {
  if (!E || !activeTouches.has(e.pointerId)) return;
  const [x, y] = mousePos(e);
  E.a_touch_move(e.pointerId, x, y);
}, { passive: false });
function touchEnd(e) {
  if (!E || !activeTouches.delete(e.pointerId)) return;
  E.a_touch_end(e.pointerId);
}
window.addEventListener("pointerup", touchEnd);
window.addEventListener("pointercancel", touchEnd);

// ---- websocket (auto-reconnect) ----
// The WebSocket backend is wss://backend-aetheria.plancksoft.net/ — Cloudflare
// terminates TLS on 443 and proxies through to the game server's plain-TCP
// :1337 listener. The page itself may be served from anywhere (IIS, the game
// server, a file server).
//
// Reconnect policy: a plain network drop retries after 1.5 s. A socket wedged
// in CONNECTING/CLOSING (handshake never completed, close never arrived) is
// torn down and retried after 5 s. A KICK does NOT auto-reconnect: the server
// closes the socket when this character is re-joined from another session
// (e.g. the desktop client), and an auto-retry here would steal the character
// back in a loop. The kick stays on screen until the user dismisses it
// (ENTER/click clears it in-canvas), after which the retry timer picks up
// again. Retries are scheduled from onclose as well as the frame loop, so a
// throttled or dead loop can't strand the client on a dead socket.
function wsUrl() {
  // Cloudflare terminates TLS on 443 and proxies to the game server's plain
  // TCP :1337 listener, so the socket is wss:// with no port. A ws:// URL (or
  // an explicit :1337) would be blocked as mixed content on the https page,
  // and Cloudflare only proxies 443.
  return "wss://backend-aetheria.plancksoft.net/";
}
let ws = null;
let wsOpen = false;
let reconnectT = 0;
let wsBorn = 0; // when the current socket was created (stuck-CONNECTING guard)
let quitDone = false; // EXIT GAME fired: socket closed + window close attempted
function scheduleReconnect() {
  if (reconnectT) return;
  // kicked / exited: wait for the user to dismiss it (or the tab to close)
  if (E && (E.a_kicked() || E.a_quit())) return;
  reconnectT = setTimeout(() => {
    reconnectT = 0;
    connect();
  }, 1500);
}
function connect() {
  const s = new WebSocket(wsUrl());
  ws = s;
  wsBorn = Date.now();
  s.binaryType = "arraybuffer";
  s.onopen = () => {
    if (ws !== s) return; // stale socket
    wsOpen = true;
    if (E) {
      E.a_net_set_open(1);
      setStatus("connected");
    }
  };
  s.onclose = () => {
    if (ws !== s) return; // stale socket
    wsOpen = false;
    if (E) E.a_net_set_open(0);
    setStatus("connection closed");
    // Schedule from the event itself: the frame loop may be throttled (hidden
    // tab) or dead (frame error), and neither should strand the socket.
    scheduleReconnect();
  };
  s.onerror = () => { if (ws === s) { try { s.close(); } catch (_) {} } };
  s.onmessage = (ev) => {
    if (ws !== s || !E) return;
    const d = new Uint8Array(ev.data);
    if (d.length === 0) return;
    const rx = E.a_net_rx_ptr();
    new Uint8Array(mem.buffer, rx, d.length).set(d);
    E.a_net_receive(d.length);
  };
}

function setStatus(s) {
  if (statusEl) statusEl.textContent = s;
}

// ---- framebuffer blit ----
// The shared framebuffer stores u32 = 0xAARRGGBB (little-endian bytes
// [B,G,R,A] — what a 32bpp BI_RGB DIB wants). A canvas ImageData wants
// [R,G,B,A], so swap the R and B byte of each pixel into a reusable
// ImageData before putImageData.
const img = new ImageData(W, H);
const img32 = new Uint32Array(img.data.buffer);

function blit() {
  // a_fb_ptr() is a BYTE offset into the wasm memory (Vec<u32>, 4-aligned)
  const p = E.a_fb_ptr();
  const fb32 = new Uint32Array(mem.buffer, p, img32.length);
  for (let i = 0; i < img32.length; i++) {
    const v = fb32[i];
    img32[i] =
      (v & 0xff000000) | // A
      ((v & 0x000000ff) << 16) | // B -> high byte of RGB
      (v & 0x0000ff00) | // G
      ((v >>> 16) & 0x000000ff); // R -> low byte of RGB
  }
  ctx.putImageData(img, 0, 0);
}

// ---- main loop ----
function loop(ts) {
  const dt = lastTs ? Math.min(100, ts - lastTs) : 16;
  lastTs = ts;

  // Retry the socket ahead of the frame work: a frame error must not be able
  // to strand the client on a dead socket. CLOSED retries right away; a socket
  // wedged in CONNECTING/CLOSING (handshake never completed, close never
  // arrived) is torn down and retried after 5 s. Never while the client was
  // kicked (see policy above) or the game was exited (EXIT GAME closed the
  // socket on purpose); once the user dismisses the kick, retries resume here.
  if (!wsOpen && (!E || (!E.a_kicked() && !E.a_quit())) && !reconnectT) {
    if (!ws || ws.readyState === WebSocket.CLOSED) {
      scheduleReconnect();
    } else if (ws.readyState !== WebSocket.OPEN && Date.now() - wsBorn > 5000) {
      try { ws.close(); } catch (_) {}
      scheduleReconnect();
    }
  }

  try {
    E.a_frame(dt | 0);
    blit();

    // drain outbound frames
    const ln = E.a_net_out_len();
    if (ln > 0 && wsOpen && ws && ws.readyState === WebSocket.OPEN) {
      const op = E.a_net_out_ptr();
      ws.send(new Uint8Array(mem.buffer, op, ln));
    }

    // EXIT GAME (options menu): close the socket + the window. window.close()
    // is blocked for tabs the script didn't open — then the loop keeps running
    // so the in-canvas exit screen stays up until the tab is closed by hand.
    if (E.a_quit() && !quitDone) {
      quitDone = true;
      try { if (ws) ws.close(); } catch (_) {}
      try { window.close(); } catch (_) {}
    }
  } catch (err) {
    // Keep the loop alive: a one-off throw must not kill the socket retries
    // for good — the status bar shows why the frame failed.
    setStatus("frame loop error: " + ((err && err.message) || err));
  }
  requestAnimationFrame(loop);
}

// ---- boot ----
(async function boot() {
  try {
    const resp = await fetch("aetheria.wasm", { cache: "no-store" });
    if (!resp.ok) throw new Error("HTTP " + resp.status);
    const bytes = await resp.arrayBuffer();
    const { instance } = await WebAssembly.instantiate(bytes, {});
    E = instance.exports;
    mem = E.memory;
    E.a_init();
    connect();
    const coarse = window.matchMedia && window.matchMedia("(pointer: coarse)").matches;
    setStatus(coarse
      ? "ready — touch: stick moves · ATK attacks · ABC keyboard · MENU panels · OPT options"
      : "ready — WASD/arrows move · LMB attack · F9 menu · ESC options");
    requestAnimationFrame(loop);
  } catch (err) {
    setStatus("failed to start: " + err.message);
    console.error(err);
  }
})();