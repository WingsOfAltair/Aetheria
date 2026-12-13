//! ============================================================================
//! Aetheria desktop — WebSocket client (RFC 6455, std-only, non-blocking)
//! ============================================================================

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{SystemTime, UNIX_EPOCH};

/// 16 random-ish bytes from the clock (client Sec-WebSocket-Key material)
fn rand_bytes(out: &mut [u8; 16]) {
    let seed: u64 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e3779b97f4a7c15);
    let mut s = seed ^ (seed >> 18) ^ 0x2545_f491_4f6c_dd1d;
    for b in out.iter_mut() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        *b = s as u8;
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(src: &[u8]) -> String {
    let mut s = String::with_capacity((src.len() + 2) / 3 * 4);
    for chunk in src.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        s.push(B64[(b[0] >> 2) as usize] as char);
        s.push(B64[((b[0] & 0b11) << 4 | (b[1] >> 4)) as usize] as char);
        s.push(if chunk.len() > 1 { B64[((b[1] & 0b1111) << 2 | (b[2] >> 6)) as usize] as char } else { '=' });
        s.push(if chunk.len() > 2 { B64[(b[2] & 0b0011_1111) as usize] as char } else { '=' });
    }
    s
}

/// Minimal RFC 6455 client over a non-blocking TcpStream.
pub struct Ws {
    pub stream: TcpStream,
    rx: Vec<u8>,
    pub closed: bool,
}

impl Ws {
    /// TCP + HTTP upgrade to ws://127.0.0.1:1337. Blocks until handshake done or error.
    pub fn connect(host: &str, port: u16) -> Result<Ws, String> {
        let mut stream = TcpStream::connect((host, port)).map_err(|e| e.to_string())?;
        stream
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;

        let mut key = [0u8; 16];
        rand_bytes(&mut key);
        let key_b64 = base64(&key);
        let req = format!(
            "GET / HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key_b64}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;

        // read until end of headers (tolerating WouldBlock)
        let mut hdr: Vec<u8> = Vec::new();
        loop {
            let mut buf = [0u8; 1024];
            match stream.read(&mut buf) {
                Ok(0) => return Err("connection closed during handshake".into()),
                Ok(n) => {
                    hdr.extend_from_slice(&buf[..n]);
                    if hdr.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                    if hdr.len() > 16384 {
                        return Err("handshake header too large".into());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(std::time::Duration::from_millis(1)),
                Err(e) => return Err(e.to_string()),
            }
        }
        if !hdr.starts_with(b"HTTP/1.1 101") {
            return Err("handshake rejected".into());
        }
        // any bytes after the header break are already-received WS frames
        let mut rx: Vec<u8> = Vec::new();
        if let Some(pos) = hdr.windows(4).position(|w| w == b"\r\n\r\n") {
            rx.extend_from_slice(&hdr[pos + 4..]);
        }
        Ok(Ws { stream, rx, closed: false })
    }

    /// Pump readable frames into `out` (concatenated payloads). Non-blocking.
    pub fn pump(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        let mut buf = [0u8; 16384];
        loop {
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    self.closed = true;
                    return Ok(());
                }
                Ok(n) => {
                    self.rx.extend_from_slice(&buf[..n]);
                    self.drain_frames(out);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    self.closed = true;
                    return Err(e.to_string());
                }
            }
        }
        Ok(())
    }

    /// Parse complete frames out of the rx buffer.
    fn drain_frames(&mut self, out: &mut Vec<u8>) {
        let mut off = 0usize;
        loop {
            if self.rx.len() < off + 2 {
                break;
            }
            let b0 = self.rx[off];
            let b1 = self.rx[off + 1];
            let opcode = b0 & 0x0f;
            let masked = b1 & 0x80 != 0;
            let mut len = (b1 & 0x7f) as usize;
            let mut idx = off + 2;
            if len == 126 {
                if self.rx.len() < idx + 2 {
                    break;
                }
                len = u16::from_be_bytes([self.rx[idx], self.rx[idx + 1]]) as usize;
                idx += 2;
            } else if len == 127 {
                if self.rx.len() < idx + 8 {
                    break;
                }
                let mut lb = [0u8; 8];
                lb.copy_from_slice(&self.rx[idx..idx + 8]);
                len = u64::from_be_bytes(lb) as usize;
                idx += 8;
            }
            let mut key = [0u8; 4];
            if masked {
                if self.rx.len() < idx + 4 {
                    break;
                }
                key.copy_from_slice(&self.rx[idx..idx + 4]);
                idx += 4;
            }
            if self.rx.len() < idx + len {
                break;
            }
            let payload = &mut self.rx[idx..idx + len];
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= key[i % 4];
                }
            }
            match opcode {
                0x1 | 0x2 => out.extend_from_slice(payload),
                0x8 => {
                    self.closed = true;
                }
                0x9 => {
                    // pong back (client frames are masked)
                    let pl = payload.to_vec();
                    let _ = self.send_op(0xA, &pl);
                }
                _ => {}
            }
            off = idx + len;
        }
        if off > 0 {
            self.rx.drain(..off);
        }
    }

    /// Send one masked data frame (opcode 0x1).
    pub fn send(&mut self, data: &[u8]) -> Result<(), String> {
        self.send_op(0x1, data)
    }

    fn send_op(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut kb = [0u8; 16];
        rand_bytes(&mut kb);
        let mask = [kb[0], kb[1], kb[2], kb[3]];
        let mut frame: Vec<u8> = Vec::with_capacity(payload.len() + 10);
        frame.push(0x80 | opcode);
        let l = payload.len();
        if l < 126 {
            frame.push(0x80 | l as u8);
        } else if l < 65536 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(l as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(l as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        // write_all with WouldBlock retry (frames are small; a few ms is fine)
        let mut written = 0usize;
        for _ in 0..200 {
            match self.stream.write(&frame[written..]) {
                Ok(0) => return Err("socket closed".into()),
                Ok(n) => written += n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(e) => return Err(e.to_string()),
            }
            if written == frame.len() {
                return Ok(());
            }
        }
        Err("send timeout".into())
    }
}
