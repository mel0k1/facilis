#!/usr/bin/env python3
# host-side helper for the guest nettest: a TCP echo server on 9001 the
# guest talks to through slirp (guest -> 10.0.2.2:9001), plus a UDP client
# that keeps poking the guest's echo server on 9000 (hostfwd).
import socket
import threading


def udp_client():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.settimeout(1.0)
    while True:
        try:
            s.sendto(b"ping udp", ("127.0.0.1", 9000))
            data, _ = s.recvfrom(4096)
            if data == b"ping udp":
                pass  # echo seen; the guest prints its own ok marker
        except OSError:
            pass


def handle(conn):
    try:
        while True:
            data = conn.recv(4096)
            if not data:
                break
            conn.sendall(data)
    except OSError:
        pass
    finally:
        conn.close()


def tcp_echo():
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("0.0.0.0", 9001))
    s.listen(8)
    while True:
        conn, _ = s.accept()
        threading.Thread(target=handle, args=(conn,), daemon=True).start()


threading.Thread(target=udp_client, daemon=True).start()
tcp_echo()
