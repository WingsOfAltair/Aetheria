#!/usr/bin/env python3
"""Focused movement test: does M_MOVE actually move the character?"""
import base64, os, socket, struct, sys, time

HOST, PORT = "127.0.0.1", 1337
M_LOGIN, M_MOVE, M_ENT_UPD = 45, 2, 103
buf = b""

def strf(s, n):
    b = s.encode()[:n]
    return b + b"\x00" * (n - len(b))

def frame(mid, payload):
    return struct.pack("<HH", mid, len(payload)) + payload

def ws_frame(payload):
    head = bytes([0x82]); n = len(payload)
    if n < 126: head += bytes([0x80 | n])
    elif n < 65536: head += bytes([0x80 | 126]) + struct.pack(">H", n)
    else: head += bytes([0x80 | 127]) + struct.pack(">Q", n)
    mask = os.urandom(4)
    return head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(payload))

def recvn(s, n):
    out = b""
    while len(out) < n:
        chunk = s.recv(n - len(out))
        if not chunk: raise EOFError
        out += chunk
    return out

def read_ws(s):
    b0 = recvn(s, 1)[0]; b1 = recvn(s, 1)[0]
    op = b0 & 0x0F; ln = b1 & 0x7F
    if ln == 126: ln = struct.unpack(">H", recvn(s, 2))[0]
    elif ln == 127: ln = struct.unpack(">Q", recvn(s, 8))[0]
    out = b""
    while len(out) < ln: out += recvn(s, ln - len(out))
    return op, out

def pump(s, seconds, frames):
    global buf
    end = time.time() + seconds
    s.settimeout(1.0)
    while time.time() < end:
        try:
            while len(buf) >= 4:
                mid, ln = struct.unpack("<HH", buf[:4])
                if len(buf) < 4 + ln: break
                body = buf[4:4 + ln]
                buf = buf[4 + ln:]
                frames.append((mid, body))
            while True:
                op, payload = read_ws(s)
                if op in (1, 2): buf += payload
                else: break
        except socket.timeout:
            pass

def char_pos(body):
    p = 0
    def u32():
        nonlocal p; v = struct.unpack("<I", body[p:p+4])[0]; p += 4; return v
    def u8():
        nonlocal p; v = body[p]; p += 1; return v
    def u16():
        nonlocal p; v = struct.unpack("<H", body[p:p+2])[0]; p += 2; return v
    def f32():
        nonlocal p; v = struct.unpack("<f", body[p:p+4])[0]; p += 4; return v
    def strf(n):
        nonlocal p; s = body[p:p+n]; p += n
        e = s.find(b"\x00")
        return s[: e if e != -1 else n].decode("utf-8", "replace")
    np_ = u32()
    for _ in range(np_):
        pid = u32(); name = strf(32); cls = u8(); zone = u32(); level = u8()
        x = f32(); y = f32()
        if name == "wirechar":
            return pid, x, y
        # skip the rest of the record
        hp = u16(); maxhp = u16(); mp = u16(); maxmp = u16()
        gold = u32(); xp = u32(); facing = f32(); flags = u8(); target = u32()
        me_ = u8(); mount = u8(); running = u8(); anim = u8()
        cd0 = f32(); cd1 = f32(); cd2 = f32(); party = u32()
    return None

def main():
    s = socket.create_connection((HOST, PORT), timeout=10)
    key = base64.b64encode(os.urandom(16)).decode()
    req = ("GET / HTTP/1.1\r\nHost: localhost:1337\r\nUpgrade: websocket\r\n"
           "Connection: Upgrade\r\nSec-WebSocket-Key: " + key +
           "\r\nSec-WebSocket-Version: 13\r\n\r\n")
    s.sendall(req.encode())
    head = b""
    while b"\r\n\r\n" not in head: head += recvn(s, 1)
    assert b"101" in head
    print("handshake ok")
    s.sendall(ws_frame(frame(M_LOGIN, bytes([0]) + strf("wiretest", 24) + strf("s3cret!", 32))))
    pump(s, 1.5, [])
    s.sendall(ws_frame(frame(40, bytes([0]) + strf("wirechar", 32) + bytes([0, 0])
                              + struct.pack("<H", 1) + bytes([0]) + struct.pack("<9H", *([50]*9)))))
    pump(s, 2.0, [])
    print("joined")
    # send M_MOVE(1, 0) every 100 ms for 3 s, watching the position
    t0 = time.time()
    it = 0
    while time.time() - t0 < 3.0:
        it += 1
        s.sendall(ws_frame(frame(M_MOVE, struct.pack("<bb", 1, 0))))
        frames = []
        tp = time.time()
        pump(s, 0.3, frames)
        print("pump took %.2fs" % (time.time() - tp))
        ents = [b for mid, b in frames if mid == M_ENT_UPD]
        pos = None
        if ents:
            try:
                pos = char_pos(ents[-1])
            except Exception as e:
                pos = "ERR:%s" % e
        print("it=%d t=%.1f ents=%d pos=%s" % (it, time.time() - t0, len(ents), pos))
    s.close()
    print("done")

if __name__ == "__main__":
    sys.exit(main())