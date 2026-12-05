#!/bin/sh
set -e
export CARGO_UNSTABLE_JSON_TARGET_SPEC=true
cd "$(dirname "$0")"
ROOT=$PWD
IMAGE=$ROOT/build/facilis.img
(cd user && RUSTFLAGS="-C relocation-model=static -C link-arg=-T$PWD/link.ld" cargo build --release --target "$PWD/x86_64-facilis.json")
mkdir -p simplex/embed
rm -f simplex/embed/*
for prog in init fetch hello clock shell gen sum fdump probe ls cat mkfile counter race zap zapkill cv cvwaiter noop pw lnk mux muxchild slots crash crashgp adv advchild heap smash err; do
    cp user/target/x86_64-facilis/release/$prog simplex/embed/$prog
done
(cd simplex && RUSTFLAGS="-Z unstable-options" cargo build)
mkdir -p build
KERNEL=$ROOT/target/x86_64-simplex/debug/simplex
img() {
    (cd tools/img && IMG_KERNEL="$KERNEL" IMG_KERNEL_MTIME="$(stat -c %Y "$KERNEL")" IMG_EMBED_DIR="$ROOT/simplex/embed" IMG_OUT="$IMAGE" cargo build --release)
}
img || (sleep 3 && img) || (sleep 5 && img)
ls -la "$IMAGE"
