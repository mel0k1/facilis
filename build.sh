#!/bin/sh
set -e
export CARGO_UNSTABLE_JSON_TARGET_SPEC=true
cd "$(dirname "$0")"
ROOT=$PWD
IMAGE=$ROOT/build/facilis.img
(cd user && RUSTFLAGS="-C relocation-model=static -C link-arg=-T$PWD/link.ld" cargo build --release --target "$PWD/x86_64-facilis.json")
mkdir -p simplex/embed
rm -f simplex/embed/*
for prog in init fetch hello clock shell gen sum fdump probe ls cat mkfile counter race zap zapkill cv cvwaiter noop pw lnk mux muxchild slots crash crashgp adv advchild heap smash err spin sigok iov fuzz; do
    cp user/target/x86_64-facilis/release/$prog simplex/embed/$prog
done
# cworld: first C program, gcc freestanding against the cward staticlib
CW=$ROOT/user/target/x86_64-facilis/release/libcward.a
CF="-O2 -ffreestanding -fno-stack-protector -fno-builtin -fno-asynchronous-unwind-tables -fno-pie -fcf-protection=none -mgeneral-regs-only"
gcc $CF -c user/cworld/cworld.c -o user/cworld/cworld.o
gcc $CF -c user/cward/stdio.c -o user/cward/stdio.o
ar rcs $CW user/cward/stdio.o
gcc -nostdlib -static -no-pie -Wl,-T,user/link.ld -Wl,--build-id=none -o simplex/embed/cworld user/cworld/cworld.o $CW
# cstdio/csig: buffered stdio and signals through cward
gcc $CF -c user/cstdio/cstdio.c -o user/cstdio/cstdio.o
gcc -nostdlib -static -no-pie -Wl,-T,user/link.ld -Wl,--build-id=none -o simplex/embed/cstdio user/cstdio/cstdio.o $CW
gcc $CF -c user/csig/csig.c -o user/csig/csig.o
gcc -nostdlib -static -no-pie -Wl,-T,user/link.ld -Wl,--build-id=none -o simplex/embed/csig user/csig/csig.o $CW
gcc $CF -c user/csgv/csgv.c -o user/csgv/csgv.o
gcc -nostdlib -static -no-pie -Wl,-T,user/link.ld -Wl,--build-id=none -o simplex/embed/csgv user/csgv/csgv.o $CW
gcc $CF -c user/cill/cill.c -o user/cill/cill.o
gcc -nostdlib -static -no-pie -Wl,-T,user/link.ld -Wl,--build-id=none -o simplex/embed/cill user/cill/cill.o $CW

(cd simplex && RUSTFLAGS="-Z unstable-options" cargo build)
mkdir -p build
KERNEL=$ROOT/target/x86_64-simplex/debug/simplex
img() {
    (cd tools/img && IMG_KERNEL="$KERNEL" IMG_KERNEL_MTIME="$(stat -c %Y "$KERNEL")" IMG_EMBED_DIR="$ROOT/simplex/embed" IMG_OUT="$IMAGE" cargo build --release)
}
img || (sleep 3 && img) || (sleep 5 && img)
ls -la "$IMAGE"
