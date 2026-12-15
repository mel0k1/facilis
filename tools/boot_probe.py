#!/usr/bin/env python3
# boot probe: ONE persistent monitor connection for the whole attempt.
# types the full test suite (keys.py flow), watches the serial log and:
#  - 'no runnable tasks, halting' -> exit 0 (pass)
#  - second 'simplex framekernel boot' banner (silent guest reset, RAM
#    survives soft reset) -> dump lk fields of NET/SCHED/HEAP_LOCK/FRAMES
#    + CPU regs + stacks over the same connection, exit 3
import pathlib, socket, sys, time, re, subprocess, bisect

sock_path = sys.argv[1] if len(sys.argv) > 1 else "/tmp/qemu-mon.sock"
log_path = "qemu.log"
KERNEL = "target/x86_64-simplex/debug/simplex"

# --- symbol table for post-mortem symbolization ---
def sym_table():
    tbl = []
    try:
        out = subprocess.run(["nm", KERNEL], capture_output=True, text=True).stdout
    except OSError:
        return tbl
    for line in out.splitlines():
        p = line.split(maxsplit=2)
        if len(p) < 3 or p[1].lower() not in ("t", "w"):
            continue
        try:
            tbl.append((int(p[0], 16), p[2]))
        except ValueError:
            pass
    tbl.sort()
    return tbl

TBL = sym_table()
ADDRS = [a for a, _ in TBL]

def demangle(name):
    segs = re.findall(r"(\d+)([A-Za-z_][A-Za-z0-9_]*)", name)
    return "::".join(s[1] for s in segs[-4:]) if segs else name

def sym(addr):
    i = bisect.bisect_right(ADDRS, addr) - 1
    if i >= 0 and addr - TBL[i][0] < 0x1000:
        return "%s+0x%x" % (demangle(TBL[i][1]), addr - TBL[i][0])
    return ""

def static_addr(marker):
    try:
        out = subprocess.run(["nm", KERNEL], capture_output=True, text=True).stdout
    except OSError:
        return None
    for line in out.splitlines():
        p = line.split(maxsplit=2)
        if len(p) >= 3 and marker in p[2]:
            try:
                return int(p[0], 16)
            except ValueError:
                pass
    return None

# --- monitor ---
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
for _ in range(40):
    try:
        s.connect(sock_path)
        break
    except OSError:
        time.sleep(0.5)
else:
    print("probe: no monitor socket", file=sys.stderr)
    sys.exit(2)
s.settimeout(0.5)

def read_log():
    try:
        return pathlib.Path(log_path).read_bytes()
    except OSError:
        return b""

def mon_recv():
    try:
        s.settimeout(0.2)
        return s.recv(65536)
    except (socket.timeout, BlockingIOError, OSError):
        return b""

def sendkey(keys):
    for k in keys:
        name = {" ": "spc", "/": "slash", "-": "minus"}.get(k, k)
        try:
            s.sendall(("sendkey %s\n" % name).encode())
        except OSError:
            print("probe: monitor closed", file=sys.stderr)
            sys.exit(2)
        time.sleep(0.1)
        mon_recv()

def banners():
    return read_log().count(b"simplex framekernel boot")

def wait_prompt(timeout, start):
    deadline = time.time() + timeout
    while time.time() < deadline:
        data = read_log()
        if b"> " in data[start:]:
            time.sleep(0.5)
            return True
        if banners() >= 2:
            print("probe: guest rebooted mid-suite (silent reset) -> post-reset sample")
            sample()
            sys.exit(3)
        time.sleep(0.3)
    return False

def run(cmd):
    start = len(read_log())
    sendkey(list(cmd) + ["ret"])
    if not wait_prompt(300, start):
        wait_prompt(300, start)

def qwords(cmd):
    s.sendall((cmd + "\n").encode())
    time.sleep(1.2)
    out = b""
    end = time.time() + 2.5
    while time.time() < end:
        c = mon_recv()
        if c:
            out += c
            end = time.time() + 0.6
    txt = re.sub(rb"\x1b\[[KD]", b"", out).decode("utf-8", "replace")
    qs = []
    for l in txt.splitlines():
        if re.match(r"^[0-9a-f]{12}: ", l):
            qs.extend(int(v, 16) for v in re.findall(r"0x[0-9a-f]{4,16}", l))
    return qs

def dump_static(name, addr, idlen):
    if addr is None:
        print("== %s: symbol not found" % name)
        return
    qs = qwords("xp /96gx 0x%x" % addr)
    if not qs:
        qs = qwords("x /96gx 0x%x" % addr)
    print("== %s @ %s (%d qwords)" % (name, hex(addr), len(qs)))
    for i in range(len(qs) - 1):
        if idlen and qs[i + 1] == idlen and 0x200000 < qs[i] < 0x300000:
            print("   holder=%s since=%sms worst=%sms busy_area=%s" %
                  (qs[i + 2], qs[i + 3], qs[i + 4], hex(qs[i - 1] if i else 0)))
            return
    for v in qs:
        if v:
            print("   ", hex(v), sym(v))

def sample():
    for cpu in ("0", "1"):
        s.sendall(("cpu %s\n" % cpu).encode())
        time.sleep(0.4)
        mon_recv()
        s.sendall(b"info registers\n")
        time.sleep(1.0)
        out = b""
        end = time.time() + 2.0
        while time.time() < end:
            c = mon_recv()
            if c:
                out += c
                end = time.time() + 0.6
        txt = re.sub(rb"\x1b\[[KD]", b"", out).decode("utf-8", "replace")
        regs = dict(re.findall(r"([A-Z]{3})=([0-9a-f]+)", txt))
        rip = int(regs.get("RIP", "0"), 16)
        rsp = int(regs.get("RSP", "0"), 16)
        print("== CPU%s RIP=%s [%s] RSP=%s RFL=%s CR3=%s" %
              (cpu, hex(rip), sym(rip), hex(rsp), regs.get("RFL"), regs.get("CR3")))
        if rsp:
            qs = qwords("x /80gx 0x%x" % rsp)
            seen = []
            for i, v in enumerate(qs):
                t = sym(v)
                if t and t not in seen:
                    seen.append(t)
                    print("  stk +%02x %s %s" % (i * 8, hex(v), t))
                if len(seen) >= 16:
                    break
    dump_static("NET lk", static_addr("3net3NET"), 3)
    dump_static("SCHED lk", static_addr("4proc5SCHED"), 5)
    dump_static("HEAP_LOCK lk", static_addr("9HEAP_LOCK"), 9)
    dump_static("FRAMES spin", static_addr("6FRAMES"), None)
    print("== probe sample done")

# --- suite typing (keys.py flow) ---
dl = time.time() + 180
while time.time() < dl and b"facilis shell ready" not in read_log():
    time.sleep(0.5)
time.sleep(1)

for cmd in ["mmapf", "fifo", "proc", "stp", "shm", "umnt", "rt", "ttin", "pgrp",
            "memmap", "proctest", "wpfork", "sigrestart", "sigmask", "poll", "sgrow",
            "mount", "rammount", "pipeq", "forktest", "hello", "clock", "pipe", "fdump", "rights",
            "mkfile", "cat tmp/note", "ls tmp", "mv tmp/note tmp/moved", "cat tmp/moved",
            "mv tmp/sub/deep tmp/deep2", "cat tmp/deep2/x", "rm -r tmp/sub", "cat tmp/sub/y",
            "zap", "cv", "race", "pw", "lnk", "mux", "slots", "heap", "smash", "err",
            "iov", "fuzz", "cworld"]:
    run(cmd)

start = len(read_log())
sendkey(list("cstdio") + ["ret"])
time.sleep(3)
sendkey(list("hi there") + ["ret"])
wait_prompt(120, start)

for cmd in ["csig", "nettest", "crash", "crashgp", "adv", "csgv", "cill"]:
    run(cmd)

start = len(read_log())
sendkey(list("spin") + ["ret"])
time.sleep(3)
s.sendall(b"sendkey ctrl-c\n")
wait_prompt(120, start)

for cmd in ["sigok", "fetch", "cat", "exit"]:
    run(cmd)

# final wait for halt; if the guest resets instead, sample the post-reset RAM
start = time.time()
while time.time() < start + 120:
    if b"no runnable tasks, halting" in read_log():
        print("probe: halt reached")
        sys.exit(0)
    if banners() >= 2:
        print("probe: guest rebooted after suite (silent reset) -> post-reset sample")
        sample()
        sys.exit(3)
    time.sleep(1)
print("probe: no halt, no reboot; final sample")
sample()
sys.exit(3)
