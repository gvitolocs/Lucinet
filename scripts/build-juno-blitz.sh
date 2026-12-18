#!/bin/bash
# LucinaNet on Blitz, static aarch64 musl. The wrappers in wrap/ come from build-juno.sh.
cd /home/user/Projects/Lucina/LucinaNet/blitz
S=/home/user/scratch/lucinanet/sysroot; W=/home/user/scratch/lucinanet/wrap
A=$(rustc +1.99.1 --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/llvm-ar
export CARGO_TARGET_DIR=/home/user/scratch/lucinanet/target-blitz
export CC_aarch64_unknown_linux_musl=$W/cc CXX_aarch64_unknown_linux_musl=$W/cxx AR_aarch64_unknown_linux_musl=$A
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=$W/cxx
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-C target-feature=+crt-static -C link-self-contained=no -C link-arg=-static -C link-arg=-lstdc++ -L $W/lib"
export BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_musl="--target=aarch64-alpine-linux-musl --sysroot=$S"
export LIBCLANG_PATH=/usr/lib/llvm-18/lib AWS_LC_SYS_CMAKE_BUILDER=0
exec cargo build -j 12 --profile ${PROFILE:-juno} --target aarch64-unknown-linux-musl
