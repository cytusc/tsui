#!/bin/bash
# Isolated lane smoke test. Needs the N1 layout and two distinct node IPs.
set -euo pipefail
umask 077
bin=$(pwd)
work=$(mktemp -d); cd "$work"; export HOME="$work" TMPDIR="$work"
v=yg$$; core=; dns=
[[ -z $(ip route show root 198.18.99.0/30) ]]
unshare -n sleep 170 & ns=$!
cleanup(){
    set +e
    [[ -z $dns ]] || kill "$dns"
    [[ -z $core ]] || kill "$core"
    [[ -z $core ]] || wait "$core"
    nft delete table ip "$v" 2>/dev/null
    ip link del "$v" 2>/dev/null
    kill "$ns"; cd /; rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' TERM INT
sleep 1
test "$(readlink /proc/$ns/ns/net)" != "$(readlink /proc/self/ns/net)"
g(){ nsenter -t "$ns" -n "$@"; }
ip link add "$v" type veth peer name eth0 netns "$ns"
ip addr add 198.18.99.1/30 dev "$v"; ip link set "$v" up
g ip link set lo up; g ip addr add 198.18.99.2/30 dev eth0; g ip link set eth0 up
g ip route add default via 198.18.99.1
nft create table ip "$v"
nft "add chain ip $v post { type nat hook postrouting priority 99; }"
nft add rule ip "$v" post oifname eth0 ip saddr 198.18.99.2 masquerade
"$bin/tsu-linux-arm64" init-groups /etc/tsu/yamabiko.toml test.toml "$@"
python3 - <<'PY'
from pathlib import Path
import tomllib,json,urllib.parse
p=Path('test.toml'); raw=p.read_text(); d=tomllib.loads(raw)
assert 'suffix,www.cloudflare.com,github' not in d['route']['rules']
raw=raw.replace('rules = [','rules = ["suffix,www.cloudflare.com,github", "cidr,104.16.125.96/32,github", ',1)
assert 'suffix,www.cloudflare.com,github' in tomllib.loads(raw)['route']['rules']
p.write_text(raw)
ips={urllib.parse.unquote(u.fragment):u.hostname for u in map(urllib.parse.urlsplit,d['nodes'])}
Path('primary').write_text(ips[d['active']]); other=next(n for n in ips if ips[n]!=ips[d['active']]);Path('other').write_text(other);Path('second').write_text(ips[other]);print('groups',len(d['lanes']),'rules',len(d['route']['rules']))
PY
nsenter -t "$ns" -n /opt/tsu/yamabiko -config "$work/test.toml" >core.log 2>&1 & core=$!
for i in {1..25}; do grep -q 'split tunnel up' core.log && break; sleep 1; done
if ! kill -0 "$core"; then grep -E 'invalid|failed|error|unknown' core.log |grep -v '://'|cut -c1-110 |tail -3; exit 1; fi
g iptables -t nat -I PREROUTING -i eth0 -s 198.18.99.1 -d 198.18.99.2 -p udp --dport 53 -j DNAT --to-destination 1.1.1.1:53
g iptables -t nat -A POSTROUTING -s 198.18.99.1 -o yamabiko0 -j MASQUERADE
"$bin/tsu-linux-arm64" host dns export test.toml 198.18.99.1 198.18.99.1:1053 198.18.99.2:53 >dns.json
"$bin/tsu-dns" <dns.json & dns=$!
sleep 1
api=http://127.0.0.1:19349
trace(){ g curl -q4fsS --max-time 10 --noproxy '*' --resolve "www.cloudflare.com:443:$1" https://www.cloudflare.com/cdn-cgi/trace |sed -n 's/^ip=//p'; }
[[ $(trace 104.16.124.96) == "$(cat primary)" ]]; echo 'default exit OK'
g curl -qfsS -X POST --max-time 25 "$api/switch?lane=github&exit=$(cat other)" | python3 -c 'import sys,json;d=json.load(sys.stdin);print("active",d["active"],[(v["name"],v["exit"]) for v in d["lanes"]])'
for domain in google.com youtubei.googleapis.com t.me chatgpt.com netflix.com github.com claude.ai spotify.com discord.com steampowered.com; do
    g curl -qfsS "$api/names/try?name=$domain" | python3 -c 'import sys,json;print(json.load(sys.stdin)["by"])'
done
for query in +tcp +notcp; do
    dig "$query" @198.18.99.1 -p 1053 +short +time=8 +tries=1 www.baidu.com A |grep -qE '^[0-9]'
done
echo 'ordinary DNS TCP/UDP OK'
# Compare the relay with an authenticated resolver, without pinning CDN IPs.
for domain in example.org www.example.org; do
    valid=$(g curl -q4fsS --max-time 10 --resolve dns.google:443:8.8.8.8 "https://dns.google/resolve?name=$domain&type=A" | python3 -c 'import json,sys; print("\n".join(r["data"] for r in json.load(sys.stdin)["Answer"] if r["type"]==1))')
    for transport in +tcp +notcp; do
        answer=$(dig "$transport" @198.18.99.1 -p 1053 +short +time=9 +tries=1 "$domain" A | awk '/^[0-9]+\./ && !a++ {print}')
        [[ -n $answer ]] && grep -Fxq "$answer" <<<"$valid" || exit 1
    done
    for type in AAAA HTTPS SVCB; do
        response=$(dig @198.18.99.1 -p 1053 +time=3 +tries=1 "$domain" "$type")
        [[ $response == *'status: NOERROR'* && $response == *'ANSWER: 0,'* ]]
    done
    echo "$domain default DNS and address hints OK"
done
[[ $(dig @198.18.99.1 -p 1053 +short doubleclick.net A) == '0.0.0.0' ]]
echo 'AdGuard block OK'
addr=$(dig @198.18.99.1 -p 1053 +short +time=8 +tries=1 www.cloudflare.com A | awk '/^[0-9]+\./ && !a++ {print}')
echo "classified answer $addr"
if [[ -z $addr ]]; then
    g iptables -t nat -nvL PREROUTING |grep 198.18.99.1
    g iptables -t nat -nvL POSTROUTING |grep 198.18.99.1
    g curl -qfsS "$api/names" |python3 -c 'import json,sys;d=json.load(sys.stdin);print(d["stats"]);print(d["recent"][:1])'
    g curl -qfsS "$api/status" |python3 -c 'import json,sys;print([l for l in json.load(sys.stdin)["lanes"] if l["name"]=="github"])'
    g dig +time=4 +tries=1 @1.1.1.1 www.cloudflare.com A |grep -E 'status:|IN[[:space:]]+A[[:space:]]|timed out'
    dig +time=5 +tries=1 @198.18.99.1 -p1053 www.cloudflare.com A |grep -E 'status:|IN[[:space:]]+A[[:space:]]|timed out'
    exit 1
fi
g curl -qfsS "$api/names" |python3 -c 'import sys,json;d=json.load(sys.stdin); print("lanes seen",[r.get("lane") for r in d["recent"] if r.get("lane")][:5])'
[[ -n $addr ]]
actual=$(trace "$addr")
[[ $actual == "$(cat second)" ]] || { echo 'unexpected group exit'; exit 1; }
echo 'independent group exit OK'
[[ $(trace 104.16.125.96) == "$(cat second)" ]]; echo 'CIDR group exit OK'
[[ $(trace 104.16.126.96) == "$(cat primary)" ]]; echo 'unmatched exit OK'
g curl -qfsS "$api/status" | python3 -c 'import sys,json,tomllib;d=json.load(sys.stdin);assert d["active"]==tomllib.load(open("test.toml","rb"))["active"];print("default unchanged")'
if [[ -f $bin/rules_tui.py ]]; then
    g python3 "$bin/rules_tui.py" "$bin/tsu-linux-arm64"
fi
