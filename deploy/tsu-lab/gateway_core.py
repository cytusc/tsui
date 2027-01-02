#!/usr/bin/python3
"""Own the TsuLab protocol core, persistence bridge and external Linux TUN."""
import importlib.util
import json
import os
from pathlib import Path
import signal
import subprocess as sp
import sys
import tempfile
import time
import tomllib
import urllib.request

BASE = Path('/opt/tsu-lab-gateway')
STATE = Path('/etc/tsu-lab-gateway/state.json')
RUN = Path('/run/tsu')
LAB = '/opt/tsu-dev/current/tsu-lab'
ADAPTER = str(BASE / 'tun2proxy-bin')
STOP = False


def command(args, **kwargs):
    return sp.run(args, check=True, timeout=12, **kwargs)


def status(port=19379):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(f'http://127.0.0.1:{port}/status', timeout=2) as response:
        return json.load(response)


def main():
    global STOP
    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, lambda *_: globals().__setitem__('STOP', True))
    spec = importlib.util.spec_from_file_location('control_bridge', BASE / 'control_bridge.py')
    bridge = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = bridge
    spec.loader.exec_module(bridge)
    state = json.loads(STATE.read_text())
    legacy = tomllib.loads(state['legacy_config'])
    tun = legacy.get('tun', 'tsu-lab0')
    if not tun or len(tun) > 15 or not all(c.isalnum() or c in '-_.' for c in tun):
        raise RuntimeError('invalid gateway TUN name')
    config = STATE.parent / 'core.toml'
    rendered = bridge.run_config(state)
    tomllib.loads(rendered)
    fd, temporary = tempfile.mkstemp(prefix='.core-', suffix='.toml', dir=STATE.parent)
    try:
        with os.fdopen(fd, 'w', encoding='utf-8') as stream:
            os.fchmod(stream.fileno(), 0o600)
            stream.write(rendered)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, config)
    finally:
        Path(temporary).unlink(missing_ok=True)
    children = []
    try:
        children.append(sp.Popen([sys.executable, str(BASE / 'control_bridge.py'), '--state', str(STATE), '--listen', '19349', '--upstream', '19379']))
        children.append(sp.Popen([sys.executable, str(BASE / 'panel_front.py')]))
        for _ in range(100):
            if STOP or children[0].poll() is not None:
                raise RuntimeError('control bridge stopped')
            try:
                with urllib.request.urlopen('http://127.0.0.1:19349/feed', timeout=1) as r:
                    if r.status == 200:
                        break
            except OSError:
                time.sleep(.1)
        else:
            raise RuntimeError('control bridge readiness timeout')
        lab = sp.Popen([LAB, '--config', str(config)], cwd=STATE.parent, env={**os.environ, 'MALLOC_ARENA_MAX': '1'})
        children.append(lab)
        (RUN / 'lab-core.pid').write_text(str(lab.pid))
        for _ in range(180):
            if STOP or any(child.poll() is not None for child in children):
                raise RuntimeError('kernel stopped before readiness')
            try:
                if status().get('active_valid'):
                    break
            except OSError:
                pass
            time.sleep(.25)
        else:
            raise RuntimeError('kernel readiness timeout')
        adapter = sp.Popen([ADAPTER, '--tun', tun, '--proxy', 'socks5://127.0.0.1:19360', '--dns', 'virtual', '--dns-addr', '8.8.8.8', '--virtual-dns-pool', '198.19.0.0/16', '--max-sessions', '1024', '--mtu', str(legacy.get('tun-mtu', 1380))])
        children.append(adapter)
        (RUN / 'lab-adapter.pid').write_text(str(adapter.pid))
        for _ in range(100):
            if adapter.poll() is not None or STOP:
                raise RuntimeError('adapter stopped before readiness')
            link = sp.run(['ip', '-j', 'link', 'show', 'dev', tun], capture_output=True, text=True)
            if link.returncode == 0:
                # --setup is off: explicitly assign the existing gateway address and bring up.
                command(['ip', 'addr', 'replace', legacy.get('tun-addr', '10.9.0.2/24'), 'dev', tun])
                command(['ip', 'link', 'set', 'dev', tun, 'mtu', str(legacy.get('tun-mtu', 1380)), 'up'])
                break
            time.sleep(.1)
        else:
            raise RuntimeError('adapter readiness timeout')
        # Only packets forwarded through lan0 enter the TUN. Local sockets keep WAN.
        command(['sysctl', '-qw', 'net.ipv4.ip_forward=1'])
        command(['sysctl', '-qw', 'net.ipv4.conf.all.rp_filter=0'])
        command(['sysctl', '-qw', 'net.ipv4.conf.default.rp_filter=0'])
        command(['sysctl', '-qw', 'net.ipv4.conf.lan0.rp_filter=0'])
        command(['sysctl', '-qw', f'net.ipv4.conf.{tun}.rp_filter=0'])
        command(['ip', '-4', 'route', 'replace', 'table', '19350', 'default', 'dev', tun])
        command(['ip', '-4', 'rule', 'add', 'pref', '19350', 'iif', 'lan0', 'lookup', '19350'])
        command(['ip', '-4', 'rule', 'add', 'pref', '19352', 'fwmark', '0x19349002', 'lookup', '19350'])
        # Serve TCP and UDP DNS locally; marked resolver sockets alone re-enter TUN.
        children.append(sp.Popen([sys.executable, str(BASE / 'dns_front.py')]))
        for protocol in ('udp', 'tcp'):
            command(['iptables', '-t', 'nat', '-I', 'PREROUTING', '1', '-i', 'lan0', '-p', protocol, '--dport', '53', '-j', 'DNAT', '--to-destination', '198.18.98.6:1054'])
        # A tiny internal client validates this exact forwarding path without LAN changes.
        command(['ip', 'link', 'add', 'lab-probe0', 'type', 'veth', 'peer', 'name', 'lab-client0'])
        command(['ip', 'addr', 'add', '198.18.99.1/30', 'dev', 'lab-probe0'])
        command(['ip', 'link', 'set', 'lab-probe0', 'up'])
        command(['ip', 'netns', 'add', 'tsu-lab-probe'])
        command(['ip', 'link', 'set', 'lab-client0', 'netns', 'tsu-lab-probe'])
        for args in [['link', 'set', 'lo', 'up'], ['addr', 'add', '198.18.99.2/30', 'dev', 'lab-client0'], ['link', 'set', 'lab-client0', 'up'], ['route', 'add', 'default', 'via', '198.18.99.1']]:
            command(['ip', 'netns', 'exec', 'tsu-lab-probe', 'ip', *args])
        command(['ip', '-4', 'rule', 'add', 'pref', '19351', 'iif', 'lab-probe0', 'lookup', '19350'])
        # The named-netns mount belongs to this process's mount namespace. Keep a
        # guardian PID so health workers can join its network namespace globally.
        guardian = sp.Popen(['ip', 'netns', 'exec', 'tsu-lab-probe', '/usr/bin/sleep', 'infinity'])
        children.append(guardian)
        (RUN / 'lab-probe.pid').write_text(str(guardian.pid))
        (RUN / 'lab-adapter-ready').write_text('external-tun2proxy\n')
        print('TsuLab gateway core and external TUN ready', flush=True)
        while not STOP:
            if any(child.poll() is not None for child in children):
                raise RuntimeError('owned gateway child stopped')
            time.sleep(.2)
    finally:
        (RUN / 'lab-adapter-ready').unlink(missing_ok=True)
        for child in reversed(children):
            if child.poll() is None:
                child.terminate()
        for child in reversed(children):
            try:
                child.wait(timeout=6)
            except sp.TimeoutExpired:
                child.kill()
                child.wait()
        # All interface/routing changes are scoped to the disposable gateway namespace.
        for args in [
            ['ip', '-4', 'rule', 'del', 'pref', '19350', 'iif', 'lan0', 'lookup', '19350'],
            ['ip', '-4', 'rule', 'del', 'pref', '19351', 'iif', 'lab-probe0', 'lookup', '19350'],
            ['ip', '-4', 'rule', 'del', 'pref', '19352', 'fwmark', '0x19349002', 'lookup', '19350'],
            *[['iptables', '-t', 'nat', '-D', 'PREROUTING', '-i', 'lan0', '-p', proto, '--dport', '53', '-j', 'DNAT', '--to-destination', '198.18.98.6:1054'] for proto in ('udp', 'tcp')],
            ['ip', '-4', 'route', 'flush', 'table', '19350'],
            ['ip', 'link', 'del', 'lab-probe0'],
            ['ip', 'netns', 'del', 'tsu-lab-probe'],
        ]:
            sp.run(args, stdout=sp.DEVNULL, stderr=sp.DEVNULL, timeout=5)


if __name__ == '__main__':
    try:
        main()
    except Exception:
        print('TsuLab gateway startup or supervision failed', file=sys.stderr, flush=True)
        raise
