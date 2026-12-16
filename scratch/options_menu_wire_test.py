#!/usr/bin/env python3
"""End-to-end wire test for the in-world options-menu LOG OUT.

Against a running aetheria-server on :1337 (raw-socket WebSocket client, no
deps): register an account, join a character, send M_LOGOUT sub 1 (the
options-menu world logout), expect the M_CREA_LIST reply with the account's
characters, then re-join to prove the entity spawns fresh.
"""
import base64
import os
import socket
import struct
import sys

HOST, PORT = "127.0.0.1", 1337
M_REGISTER, M_CREA_REQ, M_CREA_DONE, M_CREA_LIST, M_LOGOUT, M_AUTH_RESULT = 46, 40, 42, 43, 48, 47

buf = b""


def strf(s: str, n: int) -> bytes:
    b = s.encode()[:n]
    return b + b"\x00" * (n - len(b))


def frame(mid: int, payload: bytes) -> bytes:
    return struct.pack("<HH", mid, len(payload)) + payload


def ws_frame(payload: bytes) -> bytes:
    head = bytes([0x82])  # FIN + binary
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


def read_ws_payload(s: socket.socket) -> tuple[int, bytes]:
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


def recvn(s: socket.socket, n: int) -> bytes:
    out = b""
    while len(out) < n:
        chunk = s.recv(n - len(out))
        if not chunk:
            raise EOFError("socket closed")
        out += chunk
    return out


def wait_for(s: socket.socket, pred, timeout=10.0):
    """Read WS frames, parsing game frames until pred(id, body) matches."""
    global buf
    s.settimeout(timeout)
    while True:
        while len(buf) >= 4:
            mid, ln = struct.unpack("<HH", buf[:4])
            if len(buf) < 4 + ln:
                break
            body = buf[4:4 + ln]
            buf = buf[4 + ln:]
            if pred(mid, body):
                return mid, body
        op, payload = read_ws_payload(s)
        if op in (1, 2):
            buf += payload
        # op 9 (server keepalive ping): ignore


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

    # 1. register the wiretest account
    s.sendall(ws_frame(frame(M_REGISTER, bytes([0]) + strf("wiretest", 24)
                             + strf("s3cret!", 32) + strf("s3cret!", 32))))
    wait_for(s, lambda mid, b: mid == M_AUTH_RESULT)
    print("register ok")

    # 2. create + join the character
    crea = (bytes([0]) + strf("wirechar", 32) + bytes([0, 0]) + struct.pack("<H", 1)
            + bytes([0]) + struct.pack("<9H", *([50] * 9)))
    s.sendall(ws_frame(frame(M_CREA_REQ, crea)))
    wait_for(s, lambda mid, b: mid == M_CREA_DONE)
    print("crea_req ok (character in the world)")

    # 3. options-menu LOG OUT: M_LOGOUT sub 1 -> M_CREA_LIST reply
    s.sendall(ws_frame(frame(M_LOGOUT, bytes([1]))))
    mid, body = wait_for(s, lambda mid, b: mid == M_CREA_LIST)
    count = struct.unpack("<I", body[1:5])[0]
    names = []
    off = 5
    for _ in range(count):
        names.append(body[off + 4:off + 36].split(b"\x00")[0].decode())
        off += 48
    assert names == ["wirechar"], "expected ['wirechar'], got %r" % names
    print("world logout ok (M_CREA_LIST: %r)" % names)

    # 4. re-join: the entity must spawn fresh after the logout dropped it
    s.sendall(ws_frame(frame(M_CREA_REQ, crea)))
    wait_for(s, lambda mid, b: mid == M_CREA_DONE)
    print("re-join ok (fresh spawn)")

    s.close()
    print("PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())