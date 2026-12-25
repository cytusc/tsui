#!/usr/bin/env bash
# Isolated IPv4 acceptance test. Run on Linux as root with a three-node fixture.
set -euo pipefail
umask 077
: "${TSU:?path to Rust binary}" "${YAMABIKO:?path to core}" "${NODES:?path to TOML containing nodes}" "${AGH:?AdGuard Home IPv4}"
helper=$(realpath "$(dirname "$0")/provider_check.py")
for exe in "$TSU" "$YAMABIKO" "$NODES" "$helper"; do [[ $exe == /* && -f $exe ]]; done
for tool in ip nft iptables dig curl unshare nsenter python3; do command -v "$tool" >/dev/null; done
[[ $(sysctl -n net.ipv4.ip_forward) == 1 ]]
[[ -z $(ip -4 route show 198.18.99.0/30) ]]
wan=$(ip -4 route show default | awk 'NR==1 {print $5}')
[[ $wan =~ ^[a-zA-Z0-9_.-]+$ ]]
original=$(ip -4 route show default)
work=$(mktemp -d); cd "$work"; export HOME="$work" TMPDIR="$work"
v=tsup$$; table=; link=; gw=; lan=; core=; provider=
stop_core() {
    if [[ -n $core ]]; then kill "$core" 2>/dev/null || :; wait "$core" 2>/dev/null || :; core=; fi
}
cleanup() {
    set +e
    stop_core
    if [[ -s lease ]]; then lease_cmd -r >/dev/null 2>&1; fi
    for pid in "$provider" "$lan" "$gw"; do if [[ -n $pid ]]; then kill "$pid" 2>/dev/null; fi; done
    [[ -z $link ]] || ip link del "$v" 2>/dev/null
    [[ -z $table ]] || nft delete table ip "$v"
    cd /; rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
unshare -n sleep 300 & gw=$!
unshare -n sleep 300 & lan=$!
sleep 1
for pid in "$gw" "$lan"; do
    [[ $(readlink /proc/"$pid"/ns/net) != "$(readlink /proc/self/ns/net)" ]]
    nsenter -t "$pid" -n ip link set lo up
done
g(){ nsenter -t "$gw" -n "$@"; }
l(){ nsenter -t "$lan" -n "$@"; }
ip link add "$v" type veth peer name eth0 netns "$gw"; link=1
ip addr add 198.18.99.1/30 dev "$v"; ip link set "$v" up
g ip addr add 198.18.99.2/30 dev eth0; g ip link set eth0 up
g ip route add default via 198.18.99.1
nft create table ip "$v"; table=1
nft "add chain ip $v post { type nat hook postrouting priority 99; }"
nft add rule ip "$v" post oifname "$wan" ip saddr 198.18.99.2 masquerade
g ip link add lan0 type veth peer name client0 netns "$lan"
g ip addr add 172.29.239.1/30 dev lan0; g ip link set lan0 up
l ip addr add 172.29.239.2/30 dev client0; l ip link set client0 up
l ip route add default via 172.29.239.1
# Obtain a temporary LAN identity for DNS. The host's /32 return route
# is tied to the temporary veth and disappears when that link is removed.
lease_cmd() { g timeout 14 dhclient -4 -sf /bin/true -lf "$work/lease" -pf "$work/client.pid" "$@" dhcp0; }
ip link add link "$wan" name dhcp0 netns "$gw" type macvlan mode bridge
g ip link set dhcp0 up
lease_cmd -1 -d -nw >dhcp.log 2>&1 & dh=$!
for _ in {1..12}; do grep -qs 'fixed-address' lease && break; sleep 1; done
if [[ -s client.pid ]]; then kill "$(cat client.pid)" 2>/dev/null || :; fi
wait "$dh" 2>/dev/null || :
addr=$(awk '/fixed-address/ {gsub(";","",$2);print $2}' lease | tail -1)
[[ $addr == "${AGH%.*}."* && $addr != "$AGH" && $addr != "$(ip route show default | awk 'NR==1{print $3}')" ]]
[[ -z $(ip route show "$addr/32") ]]
g ip addr add "$addr/32" dev eth0
ip route add "$addr/32" via 198.18.99.2 dev "$v"
forwarding=$(g sysctl -n net.ipv4.ip_forward)
# Keep requests explicitly addressed to AdGuard outside the gateway's port-53 DNAT.
g ip route add "$AGH/32" via 198.18.99.1
for proto in udp tcp; do
    g iptables -t nat -A PREROUTING -i lan0 -d "$AGH" -p "$proto" --dport 53 -j ACCEPT
    g iptables -t nat -A POSTROUTING -s 172.29.239.2 -d "$AGH" -p "$proto" --dport 53 -j SNAT --to-source "$addr"
done
nsenter -t "$gw" -n python3 "$helper" serve "$NODES" & provider=$!
start_core() {
    nsenter -t "$gw" -n "$YAMABIKO" -config "$work/test.toml" >core.log 2>&1 & core=$!
    for _ in {1..40}; do
        kill -0 "$core" 2>/dev/null || break
        if g ip route get 104.20.23.154 | grep -q 'dev yamabiko0' && g "$TSU" --control 127.0.0.1:19349 status 2>/dev/null; then return; fi
        sleep .5
    done
    grep -Eo 'invalid config|unknown key|permission denied|File exists|no answer|gateway.enabled|failed|missing|iptables|not found' core.log | sort | uniq -c || :
    return 1
}
for _ in {1..20}; do [[ ! -f ready ]] || break; sleep .2; done
[[ -f ready ]]
start_core
g python3 "$helper" import "$TSU"
stop_core
start_core
g ip route get 104.20.23.154 | grep 'dev yamabiko0'
g ip route get "$AGH" | grep 'dev eth0'
for opt in +notcp +tcp; do
    l dig @"$AGH" "$opt" +tries=1 +time=4 +short example.com A | grep -Eq '^[0-9]+\.'
    echo "LAN AdGuard $opt OK"
done
cn=$(l dig @"$AGH" +tries=1 +time=4 +short www.baidu.com A | awk '/^[0-9]+\./ && !a++{print}')
g ip route get "$cn" from 172.29.239.2 iif lan0 | grep 'dev eth0'
l curl -q4fsS --noproxy '*' --resolve "www.baidu.com:443:$cn" --max-time 10 -o /dev/null -w 'LAN domestic HTTPS %{http_code}\n' https://www.baidu.com/
g ip route get 104.16.124.96 from 172.29.239.2 iif lan0 | grep 'dev yamabiko0'
check_exit(){
    local addr
    addr=$(l curl -qfsS --noproxy '*' --max-time 12 --resolve www.cloudflare.com:443:104.16.124.96 https://www.cloudflare.com/cdn-cgi/trace | sed -n 's/^ip=//p')
    [[ $addr == "$1" ]] && echo 'LAN exit matched' || return 1
}
check_exit "$(cat initial.ip)"
g python3 "$helper" switch "$TSU"
check_exit "$(cat selected.ip)"
[[ $(ip -4 route show default) == "$original" ]]
ip route get 104.20.23.154 | grep "dev $wan"
for unit in ${TSU_CHECK_UNITS:-ssh}; do
    systemctl is-active --quiet "$unit"
    pid=$(systemctl show -p MainPID --value "$unit")
    [[ $(readlink /proc/"$pid"/ns/net) == "$(readlink /proc/self/ns/net)" ]]
done
echo 'Configured management services remain in host network namespace'
host_ip=$(curl -q4fsS --noproxy '*' --max-time 10 --resolve www.cloudflare.com:443:104.16.124.96 https://www.cloudflare.com/cdn-cgi/trace | sed -n 's/^ip=//p')
[[ -n $host_ip && $host_ip != "$(cat initial.ip)" && $host_ip != "$(cat selected.ip)" ]]
echo 'Host HTTPS uses a separate exit'
g iptables -t nat -nvL POSTROUTING | awk '/MASQUERADE/ {print "gateway packets", $1,$7}'
stop_core
[[ $(g sysctl -n net.ipv4.ip_forward) == "$forwarding" ]]
[[ $(g iptables -t nat -S | grep -c MASQUERADE || :) == 0 ]]
echo 'Gateway cleanup OK'
