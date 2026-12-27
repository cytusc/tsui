#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
mkdir -p dist "$stage/scripts"
cp scripts/{install_linux,upgrade_linux,prepare_deploy,yamabiko_release}.py "$stage/scripts/"
python3 -I -m zipapp "$stage" -m scripts.install_linux:main -o dist/tsui-install.pyz
cd dist
python3 -I tsui-install.pyz --help >/dev/null
sha256sum tsui-install.pyz > tsui-install.pyz.sha256
