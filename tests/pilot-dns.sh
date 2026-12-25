#!/bin/bash
# Exercise pilot DNAT with an independent source. No edits to the live pilot set.
set -euo pipefail
read -r _ gateway_ip _ < <(/opt/tsu/tsubasa-tui host network)
umask 077
cd /etc/tsu
v=tsud$$
[[ -z $(ip route show root 198.18.97.0/30) ]]
[[ -e /run/netns/tsu-gw ]]
unshare -n sleep 75 & ns=$!
relay=; table=; link=
cleanup(){
    set +e
    [[ -z $table ]] || nft delete table ip "$v"
    [[ -z $link ]] || ip link del "$v"
    [[ -z $relay ]] || kill "$relay"
    kill "$ns" 2>/dev/null
}
trap cleanup EXIT
trap 'exit 1' INT TERM
sleep 1
test "$(readlink /proc/$ns/ns/net)" != "$(readlink /proc/self/ns/net)"
c(){ nsenter -t "$ns" -n "$@"; }
ip link add "$v" type veth peer name sim0 netns "$ns"; link=1
ip addr add 198.18.97.1/30 dev "$v"; ip link set "$v" up
c ip link set lo up; c ip link set sim0 up; c ip addr add 198.18.97.2/30 dev sim0
c ip route add default via 198.18.97.1
mac=$(c ip -j link show sim0 | python3 -c 'import json,sys; print(json.load(sys.stdin)[0]["address"])')
/opt/tsu/tsubasa-tui host dns export yamabiko.toml 198.18.97.2 198.18.98.5:1054 198.18.98.6:53 | setpriv --reuid=nobody --regid=nogroup --clear-groups --no-new-privs /opt/tsu/tsu-dns & relay=$!
sleep 1
kill -0 "$relay"
nft create table ip "$v"; table=1
nft "add chain ip $v pilot_dns { type nat hook prerouting priority -105; }"
for proto in tcp udp; do
    nft add rule ip "$v" pilot_dns iifname "$v" ether saddr "$mac" ip saddr 198.18.97.2 ip daddr ${gateway_ip} "$proto" dport 53 counter dnat to 198.18.98.5:1054
done
for option in +tcp +notcp; do
    for name in www.baidu.com github.com www.example.org; do
        c dig "$option" @${gateway_ip} +time=8 +tries=1 +short "$name" A | awk '/^[0-9]+\./{ok=1}END{exit !ok}'
        echo "$option $name OK"
    done
done
nft list chain ip "$v" pilot_dns | grep 'counter packets'
