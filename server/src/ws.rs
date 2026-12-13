//! ============================================================================
//! LUMENFORGE ENGINE — server::ws
//! Hand-rolled RFC 6455 WebSocket over std::net (no external crates).
//! SHA-1 + base64 implemented inline for the handshake.
//! ============================================================================

use std::io::{Read, Write};
use std::net::TcpStream;

// ---------------------------------------------------------------------------
// SHA-1 (only needed for the WebSocket accept key)
// ---------------------------------------------------------------------------
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let ml = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&ml.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let tmp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for i in 0..5 {
        out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
fn b64(data: &[u8]) -> String {
    let mut s = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        s.push(B64[(b[0] >> 2) as usize] as char);
        s.push(B64[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        s.push(if chunk.len() > 1 { B64[(((b[1] & 0xf) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        s.push(if chunk.len() > 2 { B64[(b[2] & 0x3f) as usize] as char } else { '=' });
    }
    s
}

pub const WS_MAGIC: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Parse the first HTTP request line + headers. Returns (path, headers_lowercase_map).
pub fn read_http_head(stream: &mut TcpStream) -> Result<(String, Vec<(String, String)>, Vec<u8>), String> {
    let mut buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte).map_err(|e| format!("read head: {e}"))?;
        if n == 0 {
            return Err("closed before HTTP head".into());
        }
        buf.push(byte[0]);
        if buf.len() > 8192 {
            return Err("http head too large".into());
        }
        if buf.len() >= 4 && &buf[buf.len() - 4..] == b"\r\n\r\n" {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.lines();
    let reqline = lines.next().unwrap_or("");
    let mut parts = reqline.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/").to_string();
    if method != "GET" {
        return Err(format!("method {method} not allowed"));
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    Ok((path, headers, buf))
}

/// Perform the WebSocket upgrade handshake. Returns Ok(()) if upgraded,
/// Err(reason) if the request was a plain HTTP request (caller should serve static).
pub fn ws_upgrade(stream: &mut TcpStream) -> Result<(), (String, Option<Vec<u8>>)> {
    let (path, headers, raw) = read_http_head(stream).map_err(|e| (e, None))?;
    let get = |k: &str| headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let key = match get("sec-websocket-key") {
        Some(k) => k,
        None => {
            // plain HTTP request -> let caller serve a file
            return Err((path, Some(raw)));
        }
    };
    let accept = b64(&sha1(format!("{key}{WS_MAGIC}").as_bytes()));
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(resp.as_bytes()).map_err(|e| (format!("handshake write: {e}"), None))?;
    stream.flush().ok();
    Ok(())
}

/// Read one WebSocket data frame (client frames are masked).
/// Returns None on clean EOF/close, Err on protocol error.
pub fn ws_read(stream: &mut TcpStream, buf: &mut Vec<u8>) -> Result<Vec<u8>, String> {
    buf.clear();
    let b0 = read_exact(stream, 1)?[0];
    let b1 = read_exact(stream, 1)?[0];
    let opcode = b0 & 0x0f;
    let masked = b1 & 0x80 != 0;
    let mut len = (b1 & 0x7f) as u64;
    if len == 126 {
        let e = read_exact(stream, 2)?;
        len = u16::from_be_bytes([e[0], e[1]]) as u64;
    } else if len == 127 {
        let e = read_exact(stream, 8)?;
        len = u64::from_be_bytes([e[0], e[1], e[2], e[3], e[4], e[5], e[6], e[7]]);
    }
    if len > 16 * 1024 * 1024 {
        return Err("frame too large".into());
    }
    let mut mask = [0u8; 4];
    if masked {
        let m = read_exact(stream, 4)?;
        mask.copy_from_slice(&m);
    }
    if len > 0 {
        let mut payload = vec![0u8; len as usize];
        let mut off = 0usize;
        while off < payload.len() {
            let n = stream.read(&mut payload[off..]).map_err(|e| format!("frame read: {e}"))?;
            if n == 0 {
                return Err("eof mid-frame".into());
            }
            off += n;
        }
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }
        match opcode {
            0x1 | 0x2 => return Ok(payload), // text/binary data
            0x8 => return Err("client closed".into()),
            0x9 => {
                // ping -> pong
                ws_write(stream, 0xA, &payload)?;
                return ws_read(stream, buf);
            }
            0xA => return ws_read(stream, buf), // pong
            _ => return Err(format!("bad opcode {opcode}")),
        }
    }
    match opcode {
        0x1 | 0x2 => Ok(Vec::new()),
        0x8 => Err("client closed".into()),
        _ => ws_read(stream, buf),
    }
}

/// Send one unmasked WebSocket data frame (server -> client).
pub fn ws_write(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> Result<(), String> {
    let mut head = Vec::with_capacity(14);
    head.push(0x80 | opcode); // FIN + opcode
    if payload.len() < 126 {
        head.push(payload.len() as u8);
    } else if payload.len() < 65536 {
        head.push(126);
        head.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        head.push(127);
        head.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    stream.write_all(&head).map_err(|e| format!("ws head: {e}"))?;
    if !payload.is_empty() {
        stream.write_all(payload).map_err(|e| format!("ws data: {e}"))?;
    }
    stream.flush().map_err(|e| format!("ws flush: {e}"))
}

fn read_exact(stream: &mut TcpStream, n: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; n];
    let mut off = 0;
    while off < n {
        let k = match stream.read(&mut out[off..]) {
            // The 15 s read timeout shows up as ErrorKind::TimedOut (Windows:
            // os error 10060). Tag it so the client loop can send a keepalive
            // ping instead of tearing a quiet connection down.
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return Err("ws-read-timeout".into()),
            Err(e) => return Err(format!("read: {e}")),
            Ok(k) => k,
        };
        if k == 0 {
            return Err("eof".into());
        }
        off += k;
    }
    Ok(out)
}
