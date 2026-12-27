#!/usr/bin/env bash
# Exercise the process-substitution entry and persisted command without touching the host.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export root
mkdir -p "$root"/{bin,units,cmd,proc/42,assets}
# Redirect all system paths in the test copy only. External commands are local fixtures.
# shellcheck disable=SC2016  # The sandbox paths expand when the installer runs.
sed -e 's|/usr/local/bin|$root/bin|g; s|/etc/tsubasa|$root/etc|g' \
    -e 's|/etc/systemd/system|$root/units|g; s|/var/backups/tsui|$root/backups|g' \
    -e 's|/proc/|$root/proc/|g; s|-d /run/systemd/system|-d "$root/units"|; s|-c /dev/net/tun|-d "$root"|' \
    install.sh > "$root/install.sh"
if grep -Eq '/usr/local/bin|/etc/tsubasa|/etc/systemd/system|/var/backups/tsui' "$root/install.sh"; then exit 1; fi
cat > "$root/cmd/mock" <<'MOCK'
#!/usr/bin/env bash
set -eu
case ${0##*/} in
    id) echo 0;;
    uname) if [[ $1 == -m ]]; then echo x86_64; else echo Linux; fi;;
    systemctl)
        echo "$*" >> "$root/actions"
        case $1 in
            cat) [[ -f $root/units/$2 ]];;
            show) echo 42;;
            restart)
                if [[ -f $root/fail ]]; then rm "$root/fail"; exit 1; fi
                cp "$root/bin/tsubasa-tun-jp1372" "$root/proc/42/exe";;
        esac;;
    curl)
        if [[ ${!#} == */latest ]]; then echo 'https://github.com/cytusc/tsubasa/releases/tag/v313.05-perf.2'; exit; fi
        while [[ $1 != -o ]]; do shift; done
        cp "$root/assets/${3##*/}" "$2";;
    stat) case $2 in %u) echo 0;; %a) echo 755;; %u:%a) echo 0:700;; esac;;
    readlink) echo "$root/bin/tsubasa-tun-jp1372";;
esac
MOCK
chmod +x "$root/cmd/mock"
for cmd in id uname systemctl curl stat readlink sleep ip iptables flock; do cp "$root/cmd/mock" "$root/cmd/$cmd"; done
export PATH="$root/cmd:$PATH"
for version in 313.05-perf.2 313.05-perf.3; do
    base=tsubasa-$version-linux-amd64
    dir=$root/assets/$base
    mkdir -p "$dir/deploy/systemd"
    echo 'TSUBASA_FLAGS=-mode server -streams' > "$dir/deploy/systemd/tun.env.example"
    echo 'unit' > "$dir/deploy/systemd/tsubasa-tun.service"
    printf '#!/usr/bin/env bash\necho tsubasa://fixture\n# %s\n' "$version" > "$dir/tsubasa-tun"
    chmod +x "$dir/tsubasa-tun"
    (cd "$root/assets" && tar -czf "$base.tar.gz" "$base" && sha256sum "$base.tar.gz" > "SHA256SUMS-$version")
done
bash <(cat "$root/install.sh") tsubasa --check
[[ ! -e $root/actions ]]
printf '1\nexample.test\n' | bash <(cat "$root/install.sh")
manager=$root/bin/tsubasa
bash -n "$manager"
grep -q rollback <<< "$("$manager" help)"
"$manager" status
grep -qx 'status tsubasa-tun.service' "$root/actions"
if bash "$root/install.sh" tsubasa; then exit 1; fi
mv "$root/bin/tsubasa-tun" "$root/bin/tsubasa-tun-jp1372"
cp "$root/bin/tsubasa-tun-jp1372" "$root/original"
cp "$root/etc/tun.env" "$root/config"
bash "$root/install.sh" tsubasa --manage
"$manager" check
"$manager" upgrade
if grep -q restart "$root/actions"; then exit 1; fi
"$manager" upgrade v313.05-perf.3
grep -q 'perf.3' "$root/bin/tsubasa-tun-jp1372"
"$manager" rollback
cmp "$root/original" "$root/bin/tsubasa-tun-jp1372"
touch "$root/fail"
if "$manager" update v313.05-perf.3; then exit 1; fi
[[ ! -f $root/fail ]]
cmp "$root/original" "$root/bin/tsubasa-tun-jp1372"
cmp "$root/config" "$root/etc/tun.env"
echo invalid >> "$root/assets/tsubasa-313.05-perf.3-linux-amd64.tar.gz"
if "$manager" upgrade v313.05-perf.3; then exit 1; fi
cmp "$root/original" "$root/bin/tsubasa-tun-jp1372"
touch "$root/units/yamabiko.service" "$root/units/tsu-gateway.service"
bash "$root/install.sh" yamabiko --manage --kernel official
"$root/bin/yamabikoctl" status
grep -qx 'status yamabiko.service' "$root/actions"
bash "$root/install.sh" tsui --manage
grep -q upgrade <<< "$("$root/bin/tsuictl" help)"
echo 'Bash 安装和管理测试通过'
