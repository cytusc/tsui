#!/bin/bash
# Destructive only to the test core process. Requires a running service without a pilot.
set -euo pipefail
read -r _ gateway_ip _ < <(/opt/tsu/tsubasa-tui host network)
[[ ! -e /etc/tsu/pilot && ! -e /sys/class/net/tsu-test ]]
[[ -z $(ip route show root 172.29.239.0/30) ]]
systemctl is-active --quiet tsu-gateway
name=tsu-test-client
ip netns add "$name"
cleanup() {
    set +e
    if grep -qs '^tsu-test ' /etc/tsu/pilot; then rm -f /etc/tsu/pilot; fi
    ip netns del "$name"
    tsu restart
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
client() { ip netns exec "$name" "$@"; }
ip link add tsu-test type veth peer name client0 netns "$name"
ip addr add 172.29.239.1/30 dev tsu-test
ip link set tsu-test up
client ip link set lo up
client ip addr add 172.29.239.2/30 dev client0
client ip link set client0 up
client ip route add default via 172.29.239.1
mac=$(client cat /sys/class/net/client0/address)
trace(){ "$@" curl -q4fsS --max-time 9 --noproxy '*' --resolve www.cloudflare.com:443:104.16.124.96 https://www.cloudflare.com/cdn-cgi/trace | sed -n 's/^ip=//p'; }
wan=$(trace)
[[ -n $wan && $(trace client) == "$wan" ]]
echo 'initial direct OK'
printf 'tsu-test 172.29.239.2 %s\n' "$mac" >/etc/tsu/pilot
tsu restart
wait_state(){
    for _ in {1..50}; do if grep -qsx "$1" /run/tsu/state; then return; fi; sleep 1; done
    tsu status || :; return 1
}
wait_state active
exit_ip=$(trace ip netns exec tsu-gw)
[[ -n $exit_ip && $exit_ip != "$wan" && $(trace client) == "$exit_ip" ]]
echo 'tunnel exit OK'
client curl -q4fsS --noproxy '*' --resolve "www.baidu.com:443:$(dig @${gateway_ip} +short www.baidu.com | awk '/^[0-9]+\./ && !i++{print}')" --max-time 10 -w 'domestic %{http_code}\n' -o /dev/null https://www.baidu.com/
ip netns exec tsu-gw iptables -t nat -nvL POSTROUTING | awk '$1+0>0 && /MASQUERADE/{print "packets", $1,$7}'
# Disrupt the probe only in the dedicated namespace, leaving the host alone.
ip netns exec tsu-gw iptables -I OUTPUT -d 104.16.124.96 -j REJECT
ip netns exec tsu-gw iptables -I OUTPUT -d 1.1.1.1 -p tcp --dport 443 -j REJECT
wait_state direct
[[ $(trace client) == "$wan" ]]
echo 'probe failure -> direct OK'
ip netns exec tsu-gw iptables -D OUTPUT -d 104.16.124.96 -j REJECT
ip netns exec tsu-gw iptables -D OUTPUT -d 1.1.1.1 -p tcp --dport 443 -j REJECT
wait_state active
[[ $(trace client) == "$exit_ip" ]]
echo 'health recovered OK'
old=$(cat /run/tsu/pid)
[[ $(readlink "/proc/$old/exe") == /opt/tsu/yamabiko ]]
kill -KILL "$old"
for _ in {1..15}; do [[ ! -e /sys/class/net/tsu-lan ]] && break; sleep 1; done
[[ $(trace client) == "$wan" ]]
echo 'core exit -> direct OK'
wait_state active
[[ $(cat /run/tsu/pid) != "$old" && $(trace client) == "$exit_ip" ]]
echo 'automatic restart OK'
tsu stop
[[ $(trace client) == "$wan" && ! -e /run/netns/tsu-gw ]]
! nft list table ip tsu_gateway >/dev/null 2>&1
! ip -4 rule show | grep -q '^19349:'
echo 'stop -> direct and cleanup OK'
