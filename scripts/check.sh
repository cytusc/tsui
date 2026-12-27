#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked
python3 -B tests/web_check.py target/debug/tsubasa-tui
python3 -B -m unittest discover -s tests -p 'test_*.py'
bash tests/install_bash.sh
cargo check --locked --manifest-path xtask/Cargo.toml --all-targets
for script in install.sh scripts/*.sh tests/*.sh deploy/tsu deploy/gateway deploy/install.sh; do
    bash -n "$script"
done
cargo check --locked --all-targets
python3 -B -c 'import pathlib; [compile(p.read_bytes(),str(p),"exec") for d in ("deploy","tests","scripts") for p in pathlib.Path(d).glob("*.py")]'
