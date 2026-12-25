#!/bin/sh
set -eu
umask 077
cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo 'Run as root' >&2; exit 1; }
exec ./tsu-linux-arm64 host install
