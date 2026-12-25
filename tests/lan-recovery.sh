#!/bin/bash
# Run the packaged supervisor and gateway with their own /run, config, and LAN.
set -euo pipefail
umask 077
bin=$PWD
if [[ ${1:-} != inside ]]; then
    [[ -z $(ip route show root 198.18.97.0/30) ]]
    work=$(mktemp -d); v=lab$$
    cleanup(){
        set +e
        nft delete table ip "$v" 2>/dev/null
        ip link del "$v" 2>/dev/null
        rm -rf -- "$work"
    }
    trap cleanup EXIT
    mkdir "$work"/{etc,opt,run,netns}
    if [[ ${1:-} == --rebuild ]]; then
        addr=$(dig +short www.baidu.com A |awk '/^[0-9]+\./ && !a++ {print}')
        [[ -n $addr ]]
        cp /etc/hosts "$work/hosts"
        echo "$addr www.baidu.com" >>"$work/hosts"
    fi
    cp /etc/tsu/{yamabiko.toml,GeoSite.dat} "$work/etc/"
    printf 'address = "192.168.50.2/24"\nrouter = "192.168.50.1"\n' >"$work/etc/network.toml"
    python3 - "$work/etc/yamabiko.toml" <<'PY'
from pathlib import Path
import sys, tomllib
p = Path(sys.argv[1])
data = p.read_text()
old = tomllib.loads(data)['gateway']['lan'][0]
p.write_text(data.replace(old, '192.168.50.0/24'))
PY
    echo 'eth0 192.168.50.0/24 all' >"$work/etc/pilot"
    echo '127.0.0.1:15553' >"$work/etc/dns-upstream"
    cp /opt/tsu/yamabiko "$work/opt/"
    cp tsu-linux-arm64 "$work/opt/tsubasa-tui"
    cp gateway tsu-dns "$work/opt/"
    touch "$work/etc/isolated-lab"
    chmod 755 "$work/opt/"*
    ip link add "$v" type veth peer name "p$v"
    ip addr add 198.18.97.1/30 dev "$v"; ip link set "$v" up
    nft create table ip "$v"
    nft "add chain ip $v post { type nat hook postrouting priority 99; }"
    nft add rule ip "$v" post oifname eth0 ip saddr 198.18.97.2 masquerade

    unshare --mount --net --pid --fork --kill-child --mount-proc bash "$0" inside "$work" "p$v" & lab=$!
    for _ in {1..50}; do [[ -s $work/ns ]] && break; sleep .1; done
    child=$(cat /proc/$lab/task/$lab/children | awk '{print $1}')
    test -n "$child"
    ip link set "p$v" netns "$child"
    wait "$lab"; exit
fi
work=$2
mount --make-rprivate /
mount -t sysfs sysfs /sys
mount --bind "$work/opt" /opt/tsu
mount --bind "$work/etc" /etc/tsu
mount --bind "$work/run" /run/tsu
mount --bind "$work/netns" /run/netns
if [[ -f $work/hosts ]];then mount --bind "$work/hosts" /etc/hosts;fi
[[ ! -e /run/netns/tsu-gw && ! -e /sys/class/net/eth0 ]]
echo ready >"$work/ns"
for _ in {1..50};do ip link show "$3" &>/dev/null && break; sleep .1; done
ip link set lo up
ip link add eth0 type bridge
ip link set "$3" master eth0; ip link set "$3" up
ip link set eth0 up
ip addr add 198.18.97.2/30 dev eth0
ip addr add 192.168.50.2/24 dev eth0
ip route add default via 198.18.97.1 src 198.18.97.2
sysctl -qw net.ipv4.ip_forward=1 net.ipv4.conf.all.src_valid_mark=1 net.ipv4.conf.all.rp_filter=1
iptables -t nat -A POSTROUTING -s 192.168.50.0/24 -o eth0 -j SNAT --to-source 198.18.97.2
for n in 20 22;do
    ip netns add c$n
    ip link add p$n type veth peer name lan netns c$n
    ip link set p$n master eth0; ip link set p$n up
    ip -n c$n link set lo up; ip -n c$n link set lan up
    ip -n c$n addr add 192.168.50.$n/24 dev lan
    ip -n c$n route add default via 192.168.50.2
done
trace(){ "$@" curl -q4fsS --max-time 9 --noproxy '*' --resolve www.cloudflare.com:443:104.16.124.96 https://www.cloudflare.com/cdn-cgi/trace |sed -n 's/^ip=//p'; }
python3 - <<'PY' &
import socket,struct
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM); s.bind(('127.0.0.1',15553))
while True:
    data,addr=s.recvfrom(2048)
    question=data[12:data.index(b'\0',12)+5]
    s.sendto(data[:2]+struct.pack('!5H',0x8180,1,1,0,0)+question+struct.pack('!HHHIH',0xc00c,1,1,60,4)+bytes([1,2,3,4]),addr)
PY
wan=$(trace);test -n "$wan"
/opt/tsu/gateway run >"$work/log" 2>&1 & gw=$!
finish(){
    set +e
    kill "$gw"; wait "$gw"
    /opt/tsu/gateway cleanup
    grep -E 'gateway |WAN |LAN |Error|failed|syntax|RTNETLINK|not found|invalid|Traceback' "$work/log"|grep -v '://' |tail -16|cut -c1-130
}
trap finish EXIT
await_state(){ for _ in {1..75};do kill -0 "$gw" && grep -qsx "$1" /run/tsu/state && return; kill -0 "$gw" || return 1; sleep .5; done;return 1; }
await_state active
exit_ip=$(trace ip netns exec tsu-gw); [[ -n $exit_ip && $exit_ip != "$wan" ]]
for n in 20 22;do
    [[ $(trace ip netns exec c$n) == "$exit_ip" ]]
    ip netns exec c$n dig +time=8 +tries=1 @192.168.50.2 +short www.example.org | awk '/^[0-9]+\./ && $1!="1.2.3.4"{ok=1}END{exit !ok}'
    echo "client $n tunnel OK"
done
[[ $(trace) == "$wan" ]]; echo 'host direct OK'
for _ in {1..14}; do grep -qs '192.168.50.20' /run/tsu/devices && break; sleep 1; done
grep -q '192.168.50.20' /run/tsu/devices
ip -n c20 addr del 192.168.50.20/24 dev lan
ip -n c20 addr add 192.168.50.21/24 dev lan
ip -n c20 route replace default via 192.168.50.2
[[ $(trace ip netns exec c20) == "$exit_ip" ]]; echo 'changed address OK'
ip route del default; await_state direct
ip route add default via 198.18.97.1 src 198.18.97.2; await_state active
[[ $(trace ip netns exec c22) == "$exit_ip" ]]; echo 'route recovery OK'
ip netns exec tsu-gw iptables -I OUTPUT -d 104.16.124.96 -j REJECT
ip netns exec tsu-gw iptables -I OUTPUT -d 1.1.1.1 -p tcp --dport 443 -j REJECT
await_state direct
[[ $(trace ip netns exec c22) == "$wan" ]]; echo 'probe fallback OK'
ip netns exec tsu-gw iptables -D OUTPUT -d 104.16.124.96 -j REJECT
ip netns exec tsu-gw iptables -D OUTPUT -d 1.1.1.1 -p tcp --dport 443 -j REJECT
await_state active
[[ $(trace ip netns exec c22) == "$exit_ip" ]];echo 'probe recovery OK'
if [[ -f $bin/strategy_check.py ]]; then
    ip netns exec tsu-gw python3 -B "$bin/strategy_check.py" --lab
fi
if [[ -f $work/hosts ]]; then
    /opt/tsu/tsubasa-tui host pilot wan-ok
    ip netns exec tsu-gw iptables -I OUTPUT -d 104.16.124.96 -j REJECT
    ip netns exec tsu-gw iptables -I OUTPUT -d 1.1.1.1 -p tcp --dport 443 -j REJECT
    await_state direct
    for _ in {1..82}; do kill -0 "$gw" 2>/dev/null || break; sleep 1; done
    ! kill -0 "$gw" 2>/dev/null
    grep -q 'tunnel failed repeatedly' "$work/log"
    # Reproduce the unit's KillMode and ExecStopPost inside the private PID namespace.
    [[ $$ == 1 && -e /etc/tsu/isolated-lab ]]
    kill "$(cat /run/tsu/pid)"
    pkill -x tsu-dns || :
    sleep 1
    /opt/tsu/gateway cleanup
    /opt/tsu/gateway run >>"$work/log" 2>&1 & gw=$!
    await_state active
    [[ $(trace ip netns exec c22) == "$exit_ip" ]]
    echo 'persistent fault: rebuild requested and fresh gateway verified'
fi
