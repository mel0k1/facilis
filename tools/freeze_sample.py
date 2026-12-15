#!/usr/bin/env python3
# freeze forensics for CI: connect to the qemu monitor of a stuck guest and
# dump CPU regs, stacks (symbolized against the freshly built kernel) and the
# lk fields of the NET / SCHED / HEAP_LOCK statics into the CI log
import socket, re, subprocess, bisect, time

MON = "/tmp/qemu-mon.sock"
KERNEL = "target/x86_64-simplex/debug/simplex"

def nm_lines():
    r = subprocess.run(["nm", KERNEL], capture_output=True, text=True)
    return r.stdout.splitlines()

def sym_table():
    tbl = []
    for line in nm_lines():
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
    for line in nm_lines():
        p = line.split(maxsplit=2)
        if len(p) >= 3 and p[0] != "" and marker in p[2]:
            try:
                return int(p[0], 16)
            except ValueError:
                pass
    return None

class Mon:
    def __init__(self, path=MON):
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.s.connect(path)
        self.s.settimeout(1.2)
        self.drain()
    def drain(self):
        out = b""
        while True:
            try:
                c = self.s.recv(65536)
                if not c:
                    break
                out += c
            except (socket.timeout, BlockingIOError):
                break
        return out
    def cmd(self, text, wait=1.5):
        self.s.sendall((text + "\n").encode())
        time.sleep(wait)
        return re.sub(r"\x1b\[[KD]", "", self.drain().decode("utf-8", "replace"))
    def qwords(self, cmd):
        out = self.cmd(cmd, 2.0)
        qs = []
        for l in out.splitlines():
            if re.match(r"^[0-9a-f]{12}: ", l):
                qs.extend(int(v, 16) for v in re.findall(r"0x[0-9a-f]{4,16}", l))
        return qs

def dump_static(m, name, addr, idlen):
    if addr is None:
        print("== %s: symbol not found" % name)
        return
    qs = m.qwords("xp /96gx 0x%x" % addr)
    if not qs:
        qs = m.qwords("x /96gx 0x%x" % addr)
    print("== %s @ %s (%d qwords)" % (name, hex(addr), len(qs)))
    for i in range(len(qs) - 1):
        if idlen and qs[i + 1] == idlen and 0x200000 < qs[i] < 0x300000:
            print("   holder=%s since=%sms worst=%sms busy_area=%s" %
                  (qs[i + 2], qs[i + 3], qs[i + 4], hex(qs[i - 1] if i else 0)))
            return
    nz = [(hex(v), sym(v)) for v in qs if v]
    for v, s in nz[:12]:
        print("   ", v, s)

def main():
    try:
        m = Mon()
    except OSError as e:
        print("freeze sample: no monitor:", e)
        return
    for cpu in ("0", "1"):
        m.cmd("cpu " + cpu)
        out = m.cmd("info registers", 1.6)
        regs = dict(re.findall(r"([A-Z]{3})=([0-9a-f]+)", out))
        rip = int(regs.get("RIP", "0"), 16)
        rsp = int(regs.get("RSP", "0"), 16)
        print("== CPU%s RIP=%s [%s] RSP=%s RFL=%s CR3=%s" %
              (cpu, hex(rip), sym(rip), hex(rsp), regs.get("RFL"), regs.get("CR3")))
        if rsp:
            qs = m.qwords("x /80gx 0x%x" % rsp)
            seen = []
            for i, v in enumerate(qs):
                s = sym(v)
                if s and s not in seen:
                    seen.append(s)
                    print("  stk +%02x %s %s" % (i * 8, hex(v), s))
                if len(seen) >= 16:
                    break
    dump_static(m, "NET lk", static_addr("3net3NET"), 3)
    dump_static(m, "SCHED lk", static_addr("4proc5SCHED"), 5)
    dump_static(m, "HEAP_LOCK lk", static_addr("9HEAP_LOCK"), 9)
    dump_static(m, "FRAMES spin", static_addr("6FRAMES"), None)
    print("== freeze sample done")

main()
