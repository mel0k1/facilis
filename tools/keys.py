import socket
import sys
import time

sock_path = sys.argv[1]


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


s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(sock_path)
s.settimeout(0.5)
time.sleep(1)
try:
    s.recv(4096)
except socket.timeout:
    pass
time.sleep(6)
type_keys(s, list("hello") + ["ret"])
time.sleep(2)
type_keys(s, list("clock") + ["ret"])
time.sleep(4)
type_keys(s, list("pipe") + ["ret"])
time.sleep(3)
type_keys(s, list("fdump") + ["ret"])
time.sleep(2)
type_keys(s, list("rights") + ["ret"])
time.sleep(3)
type_keys(s, list("mkfile") + ["ret"])
time.sleep(4)
type_keys(s, list("cat tmp/note") + ["ret"])
time.sleep(2)
type_keys(s, list("ls tmp") + ["ret"])
time.sleep(2)
type_keys(s, list("mv tmp/note tmp/moved") + ["ret"])
time.sleep(2)
type_keys(s, list("cat tmp/moved") + ["ret"])
time.sleep(2)
type_keys(s, list("mv tmp/sub/deep tmp/deep2") + ["ret"])
time.sleep(2)
type_keys(s, list("cat tmp/deep2/x") + ["ret"])
time.sleep(2)
type_keys(s, list("rm -r tmp/sub") + ["ret"])
time.sleep(2)
type_keys(s, list("cat tmp/sub/y") + ["ret"])
time.sleep(2)
type_keys(s, list("zap") + ["ret"])
time.sleep(4)
type_keys(s, list("cv") + ["ret"])
time.sleep(5)
type_keys(s, list("race") + ["ret"])
time.sleep(5)
type_keys(s, list("pw") + ["ret"])
time.sleep(3)
type_keys(s, list("lnk") + ["ret"])
time.sleep(3)
type_keys(s, list("mux") + ["ret"])
time.sleep(5)
type_keys(s, list("slots") + ["ret"])
time.sleep(10)
type_keys(s, list("heap") + ["ret"])
time.sleep(4)
type_keys(s, list("smash") + ["ret"])
time.sleep(3)
type_keys(s, list("err") + ["ret"])
time.sleep(3)
type_keys(s, list("crash") + ["ret"])
time.sleep(3)
type_keys(s, list("crashgp") + ["ret"])
time.sleep(3)
type_keys(s, list("adv") + ["ret"])
time.sleep(5)
type_keys(s, list("fetch") + ["ret"])
time.sleep(3)
type_keys(s, list("cat") + ["ret"])
time.sleep(2)
type_keys(s, list("exit") + ["ret"])
time.sleep(2)
s.close()
