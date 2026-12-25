#!/usr/bin/env bash
# Build the public artifacts from an explicit list. Do not archive the worktree.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p build dist
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER:-rust-lld}
export CC_aarch64_unknown_linux_musl=${CC_aarch64_unknown_linux_musl:-aarch64-linux-gnu-gcc}
export AR_aarch64_unknown_linux_musl=${AR_aarch64_unknown_linux_musl:-aarch64-linux-gnu-ar}
# Avoid embedding developer paths in Rust panic locations, including on Windows.
export CARGO_ENCODED_RUSTFLAGS
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$PWD=/tsui"$'\x1f'"--remap-path-prefix=$HOME=/builder"
npm --prefix web ci
npm --prefix web run build
cargo build --release --target aarch64-unknown-linux-musl --locked
cp target/aarch64-unknown-linux-musl/release/tsubasa-tui build/tsu-linux-arm64
cp target/aarch64-unknown-linux-musl/release/tsu-dns build/tsu-dns
cargo run --locked --manifest-path xtask/Cargo.toml -- linux
