import pathlib
import socket
import sys
import time

sock_path = sys.argv[1]
log_path = "qemu.log"

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(sock_path)
s.settimeout(0.5)


def read_log():
    try:
        return pathlib.Path(log_path).read_bytes()
    except OSError:
        return b""


def wait_data(mark, timeout, start):
    """Wait until `mark` appears in the serial log after byte offset `start`."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        data = read_log()
        if mark in data[start:]:
            return True
        time.sleep(0.3)
    return False


def wait_prompt(timeout=180):
    if wait_data(b"> ", timeout, len(read_log())):
        time.sleep(0.5)
        return True
    print("keys: prompt timeout, continuing", file=sys.stderr)
    return False


def type_keys(sock, keys):
    for k in keys:
        name = {" ": "spc", "/": "slash", "-": "minus"}.get(k, k)
        sock.sendall(f"sendkey {name}\n".encode())
        time.sleep(0.1)
        try:
            sock.settimeout(0.2)
            sock.recv(4096)
        except (socket.timeout, BlockingIOError):
            pass


def run(cmd):
    type_keys(s, list(cmd) + ["ret"])
    wait_prompt()


if not wait_data(b"facilis shell ready", 180, 0):
    print("keys: shell never ready", file=sys.stderr)
time.sleep(1)

for cmd in ["mmapf", "fifo", "proc", "stp", "shm", "umnt", "rt", "ttin", "pgrp",
            "memmap", "proctest", "wpfork", "sigrestart", "sigmask", "poll", "sgrow",
            "mount", "pipeq", "forktest", "hello", "clock", "pipe", "fdump", "rights",
            "mkfile", "cat tmp/note", "ls tmp", "mv tmp/note tmp/moved", "cat tmp/moved",
            "mv tmp/sub/deep tmp/deep2", "cat tmp/deep2/x", "rm -r tmp/sub", "cat tmp/sub/y",
            "zap", "cv", "race", "pw", "lnk", "mux", "slots", "heap", "smash", "err",
            "iov", "fuzz", "cworld"]:
    run(cmd)

# cstdio reads a stdin line before it finishes
type_keys(s, list("cstdio") + ["ret"])
time.sleep(3)
type_keys(s, list("hi there") + ["ret"])
wait_prompt(120)

for cmd in ["csig", "crash", "crashgp", "adv", "csgv", "cill"]:
    run(cmd)

# spin loops forever; interrupt it with ^C
type_keys(s, list("spin") + ["ret"])
time.sleep(3)
s.sendall(b"sendkey ctrl-c\n")
wait_prompt(120)

run("sigok")
run("fetch")
run("cat")
run("exit")

wait_data(b"no runnable tasks, halting", 120, len(read_log()))
s.close()
