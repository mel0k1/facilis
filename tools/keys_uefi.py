import pathlib
import socket
import sys
import time

sock_path = sys.argv[1]
log_path = "qemu-uefi.log"

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(sock_path)
s.settimeout(0.5)


def read_log():
    try:
        return pathlib.Path(log_path).read_bytes()
    except OSError:
        return b""


def wait_data(mark, timeout, start):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if mark in read_log()[start:]:
            return True
        time.sleep(0.3)
    return False


def wait_prompt(timeout, start):
    if wait_data(b"> ", timeout, start):
        time.sleep(0.5)
        return True
    print("keys-uefi: prompt timeout", file=sys.stderr)
    return False


def type_keys(sock, keys):
    for k in keys:
        name = {" ": "spc", "/": "slash", "-": "minus"}.get(k, k)
        try:
            sock.sendall(f"sendkey {name}\n".encode())
        except OSError:
            print("keys-uefi: monitor closed, stopping", file=sys.stderr)
            sys.exit(0)
        time.sleep(0.1)
        try:
            sock.settimeout(0.2)
            sock.recv(4096)
        except (socket.timeout, BlockingIOError, OSError):
            pass


def run(cmd):
    start = len(read_log())
    type_keys(s, list(cmd) + ["ret"])
    wait_prompt(120, start)


# OVMF + TCG boots slower than the BIOS path, so the shell wait is long
if not wait_data(b"facilis shell ready", 300, 0):
    print("keys-uefi: shell never ready", file=sys.stderr)
    sys.exit(1)
time.sleep(1)

for cmd in ["hello", "clock", "ls"]:
    run(cmd)

run("exit")
wait_data(b"no runnable tasks, halting", 120, len(read_log()))
s.close()
