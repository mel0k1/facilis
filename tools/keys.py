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


def wait_prompt(timeout, start):
    """Wait for the shell prompt printed after byte offset `start`."""
    if wait_data(b"> ", timeout, start):
        time.sleep(0.5)
        return True
    print("keys: prompt timeout, continuing", file=sys.stderr)
    return False


def type_keys(sock, keys):
    for k in keys:
        name = {" ": "spc", "/": "slash", "-": "minus"}.get(k, k)
        try:
            sock.sendall(f"sendkey {name}\n".encode())
        except OSError:
            print("keys: monitor closed, stopping", file=sys.stderr)
            sys.exit(0)
        time.sleep(0.1)
        try:
            sock.settimeout(0.2)
            sock.recv(4096)
        except (socket.timeout, BlockingIOError, OSError):
            pass


def run(cmd):
    # cursor BEFORE typing: a fast command may print its next prompt
    # before we finish reading the file size, so a cursor taken after
    # typing would wait forever for a prompt that already exists
    start = len(read_log())
    type_keys(s, list(cmd) + ["ret"])
    # 300s: slow CI TCG tests must not time out and desync the typing
    if not wait_prompt(300, start):
        # one re-sync attempt before giving up on this command
        wait_prompt(300, start)


if not wait_data(b"facilis shell ready", 180, 0):
    print("keys: shell never ready", file=sys.stderr)
time.sleep(1)

for cmd in ["mmapf", "fifo", "proc", "stp", "shm", "umnt", "rt", "ttin", "pgrp",
            "memmap", "proctest", "wpfork", "sigrestart", "sigmask", "poll", "sgrow", "exectest", "dynspawn", "pathtest",
            "mount", "rammount", "pipeq", "forktest", "hello", "clock", "pipe", "fdump", "rights",
            "mkfile", "cat tmp/note", "ls tmp", "mv tmp/note tmp/moved", "cat tmp/moved",
            "mv tmp/sub/deep tmp/deep2", "cat tmp/deep2/x", "rm -r tmp/sub", "cat tmp/sub/y",
            "zap", "cv", "race", "pw", "lnk", "mux", "slots", "heap", "smash", "err",
            "iov", "fuzz", "cworld"]:
    run(cmd)

# cstdio reads a stdin line before it finishes
start = len(read_log())
type_keys(s, list("cstdio") + ["ret"])
time.sleep(3)
type_keys(s, list("hi there") + ["ret"])
wait_prompt(120, start)

for cmd in ["csig", "nettest", "ping", "crash", "crashgp", "adv", "csgv", "cill"]:
    run(cmd)

# spin loops forever; interrupt it with ^C
start = len(read_log())
type_keys(s, list("spin") + ["ret"])
time.sleep(3)
try:
    s.sendall(b"sendkey ctrl-c\n")
except OSError:
    print("keys: monitor closed, stopping", file=sys.stderr)
    sys.exit(0)
wait_prompt(120, start)

run("sigok")
run("fetch")
run("cat")
run("exit")

wait_data(b"no runnable tasks, halting", 120, len(read_log()))
s.close()
