#!/usr/bin/env python3
"""Runtime probe for the aggro bar: what does a LIVE server actually put on
the wire for monster targets?

Joins a character, collects M_ENT_UPD frames for a few seconds, decodes the
player + monster records, and reports every monster near the character with
its target and the bar color the client would paint (red if target != 0,
blue otherwise). Also tries M_ATTACK on the nearest monster to force the
aggro-on-hit path.
"""
import base64
import os
import socket
import struct
import sys
import time

HOST, PORT = "127.0.0.1", 1337
M_REGISTER, M_CREA_REQ, M_CREA_DONE = 46, 40, 42
M_AUTH_RESULT, M_ATTACK, M_ENT_UPD, M_MOVE = 47, 3, 103, 2
M_LOGIN = 45

buf = b""


def strf(s: str, n: int) -> bytes:
    b = s.encode()[:n]
    return b + b"\x00" * (n - len(b))


def frame(mid: int, payload: bytes) -> bytes:
    return struct.pack("<HH", mid, len(payload)) + payload


def ws_frame(payload: bytes) -> bytes:
    head = bytes([0x82])
    n = len(payload)
    if n < 126:
        head += bytes([0x80 | n])
    elif n < 65536:
        head += bytes([0x80 | 126]) + struct.pack(">H", n)
    else:
        head += bytes([0x80 | 127]) + struct.pack(">Q", n)
    mask = os.urandom(4)
    head += mask
    return head + bytes(b ^ mask[i % 4] for i, b in enumerate(payload))


def recvn(s, n):
    out = b""
    while len(out) < n:
        chunk = s.recv(n - len(out))
        if not chunk:
            raise EOFError("socket closed")
        out += chunk
    return out


def read_ws_payload(s):
    b0 = recvn(s, 1)[0]
    b1 = recvn(s, 1)[0]
    op = b0 & 0x0F
    ln = b1 & 0x7F
    if ln == 126:
        ln = struct.unpack(">H", recvn(s, 2))[0]
    elif ln == 127:
        ln = struct.unpack(">Q", recvn(s, 8))[0]
    out = b""
    while len(out) < ln:
        out += recvn(s, ln - len(out))
    return op, out


def pump(s, seconds, frames):
    """Collect game frames for `seconds`."""
    global buf
    end = time.time() + seconds
    s.settimeout(1.0)
    while time.time() < end:
        try:
            while len(buf) >= 4:
                mid, ln = struct.unpack("<HH", buf[:4])
                if len(buf) < 4 + ln:
                    break
                body = buf[4:4 + ln]
                buf = buf[4 + ln:]
                if mid == M_ENT_UPD:
                    frames.append(body)
                else:
                    frames.append((mid, body))
            while True:
                op, payload = read_ws_payload(s)
                if op in (1, 2):
                    buf += payload
                else:
                    break
        except socket.timeout:
            pass


def decode_ent_upd(body):
    """Decode an M_ENT_UPD payload: players + monsters."""
    r = struct.unpack
    p = 0

    def u8():
        nonlocal p
        v = body[p]
        p += 1
        return v

    def u16():
        nonlocal p
        v = r("<H", body[p:p + 2])[0]
        p += 2
        return v

    def u32():
        nonlocal p
        v = r("<I", body[p:p + 4])[0]
        p += 4
        return v

    def f32():
        nonlocal p
        v = r("<f", body[p:p + 4])[0]
        p += 4
        return v

    def strf(n):
        nonlocal p
        s = body[p:p + n]
        p += n
        end = s.find(b"\x00")
        return s[: end if end != -1 else n].decode("utf-8", "replace")

    np_ = u32()
    players = []
    for _ in range(np_):
        pid = u32()
        name = strf(32)
        cls = u8()
        zone = u32()
        level = u8()
        x = f32()
        y = f32()
        hp = u16()
        maxhp = u16()
        mp = u16()
        maxmp = u16()
        gold = u32()
        xp = u32()
        facing = f32()
        flags = u8()
        target = u32()
        max_ench = u8()
        mount = u8()
        running = u8()
        anim = u8()
        cd0, cd1, cd2 = f32(), f32(), f32()
        party = u32()
        players.append(dict(id=pid, name=name, cls=cls, zone=zone, level=level,
                            x=x, y=y, hp=hp, maxhp=maxhp, flags=flags,
                            target=target))
    monsters = []
    nm = u32()
    for _ in range(nm):
        mid = u32()
        key = strf(24)
        zone = u32()
        x = f32()
        y = f32()
        hp = u16()
        maxhp = u16()
        level = u8()
        size = u8()
        flags = u8()
        target = u32()
        monsters.append(dict(id=mid, key=key, zone=zone, x=x, y=y, hp=hp,
                             maxhp=maxhp, level=level, size=size, flags=flags,
                             target=target))
    return players, monsters


def main():
    s = socket.create_connection((HOST, PORT), timeout=10)
    key = base64.b64encode(os.urandom(16)).decode()
    req = (
        "GET / HTTP/1.1\r\nHost: localhost:1337\r\nUpgrade: websocket\r\n"
        "Connection: Upgrade\r\nSec-WebSocket-Key: " + key +
        "\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )
    s.sendall(req.encode())
    head = b""
    while b"\r\n\r\n" not in head:
        head += recvn(s, 1)
    assert b"101" in head, "handshake failed: %r" % head
    print("handshake ok")

    # login (fall back to register if the account doesn't exist yet)
    s.sendall(ws_frame(frame(M_LOGIN, bytes([0]) + strf("wiretest", 24) + strf("s3cret!", 32))))
    s.settimeout(10)
    got = []
    pump(s, 2.0, got)
    auth = [g for g in got if isinstance(g, tuple) and g[0] == M_AUTH_RESULT]
    if auth and auth[0][1][2] != 0:  # code != AUTH_OK
        print("login code=%d -> register" % auth[0][1][2])
        s.sendall(ws_frame(frame(M_REGISTER, bytes([0]) + strf("wiretest", 24)
                                     + strf("s3cret!", 32) + strf("s3cret!", 32))))
        pump(s, 2.0, got)
    print("register ok")

    crea = (bytes([0]) + strf("wirechar", 32) + bytes([0, 0]) + struct.pack("<H", 1)
            + bytes([0]) + struct.pack("<9H", *([50] * 9)))
    s.sendall(ws_frame(frame(M_CREA_REQ, crea)))
    got = []
    pump(s, 3.0, got)
    print("crea sent; collecting frames...")

    # let the sim run a few seconds so monsters near the char act on aggro
    frames = []
    pump(s, 4.0, frames)
    ent = [f for f in frames if isinstance(f, bytes)]
    print("ent_upd frames collected:", len(ent))
    if not ent:
        print("NO ENT_UPD — abort")
        return 1
    body = None
    players, monsters = None, None
    for cand in reversed(ent):
        try:
            players, monsters = decode_ent_upd(cand)
            body = cand
            break
        except Exception:
            continue
    if body is None:
        print("no decodable ent_upd frame; lengths:", [len(f) for f in ent[-5:]])
        return 1
    print("payload len of decoded frame:", len(body))
    print("players:", len(players), " monsters:", len(monsters))
    me = [p for p in players if p["name"] == "wirechar"]
    if not me:
        print("wirechar not found; players:", [(p["id"], p["name"]) for p in players])
        return 1
    me = me[0]
    pid, zone, cx, cy = me["id"], me["zone"], me["x"], me["y"]
    print("char: pid=%d zone=%d at (%.1f, %.1f)" % (pid, zone, cx, cy))
    near = []
    for m in monsters:
        if m["zone"] != zone:
            continue
        d = ((m["x"] - cx) ** 2 + (m["y"] - cy) ** 2) ** 0.5
        near.append((d, m))
    near.sort(key=lambda t: t[0])
    print("monsters in zone (nearest 15):")
    for d, m in near[:15]:
        bar = "RED" if m["target"] != 0 else "BLUE"
        print("  d=%5.1f id=%-5d %-10s hp=%d/%d target=%-5d bar=%s" % (
            d, m["id"], m["key"], m["hp"], m["maxhp"], m["target"], bar))
    # force aggro: walk to the nearest monster, then attack it
    if near:
        d0, m0 = near[0]
        cur = body
        deadline = time.time() + 30
        print("walking to monster id=%d (d=%.1f)..." % (m0["id"], d0))
        last_d = None
        while time.time() < deadline:
            try:
                players, monsters = decode_ent_upd(cur)
            except Exception:
                break
            me = [p for p in players if p["name"] == "wirechar"]
            mm = [m for m in monsters if m["id"] == m0["id"]]
            if not me or not mm:
                break
            me = me[0]
            mm = mm[0]
            d = ((mm["x"] - me["x"]) ** 2 + (mm["y"] - me["y"]) ** 2) ** 0.5
            step_n = globals().get("step_n", 0)
            if step_n < 12 or abs(d - (last_d if last_d is not None else -99)) > 3.0:
                print("  d=%.1f char=(%.1f,%.1f) mon=(%.1f,%.1f) target=%d" % (
                    d, me["x"], me["y"], mm["x"], mm["y"], mm["target"]))
                last_d = d
            step_n += 1
            globals()["step_n"] = step_n
            if d <= 1.6:
                break
            dx = 1 if mm["x"] > me["x"] else (-1 if mm["x"] < me["x"] else 0)
            dy = 1 if mm["y"] > me["y"] else (-1 if mm["y"] < me["y"] else 0)
            s.sendall(ws_frame(frame(M_MOVE, struct.pack("<bb", dx, dy))))
            frames2 = []
            pump(s, 0.4, frames2)
            ent2 = [f for f in frames2 if isinstance(f, bytes)]
            if ent2:
                cur = ent2[-1]
        # attack
        print("attacking monster id=%d" % m0["id"])
        s.sendall(ws_frame(frame(M_ATTACK, struct.pack("<I", m0["id"]))))
        frames3 = []
        pump(s, 2.0, frames3)
        ent3 = [f for f in frames3 if isinstance(f, bytes)]
        if ent3:
            _, monsters3 = decode_ent_upd(ent3[-1])
            hit = [m for m in monsters3 if m["id"] == m0["id"]]
            if hit:
                m = hit[0]
                bar = "RED" if m["target"] != 0 else "BLUE"
                print("after attack: monster id=%d target=%d (pid=%d) bar=%s" % (
                    m["id"], m["target"], pid, bar))
            else:
                print("monster not found in follow-up frame")
        else:
            print("no follow-up ent_upd")
    s.close()
    print("PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())