"""Exercise the Rust strategy worker only inside lan-recovery's private namespaces."""
import json
from pathlib import Path
import subprocess
import sys
from urllib.request import ProxyHandler, build_opener

STATE = Path('/run/tsu/lab-state.json')


def strategy(*args):
    subprocess.run(['/opt/tsu/tsubasa-tui', 'host', 'strategy', 'lab', *args], check=True)


def exits():
    with build_opener(ProxyHandler({})).open('http://127.0.0.1:19349/status', timeout=10) as response:
        status = json.load(response)
    return {'': status['active'], **{lane['name']: lane['exit'] for lane in status.get('lanes', [])}}


def reset(release=False):
    state = json.loads(STATE.read_text())
    state['next'] = 0
    if release:
        state['history']['']['hold'] = 0
    STATE.write_text(json.dumps(state))


if __name__ == '__main__':
    if '--lab' not in sys.argv or not Path('/etc/tsu/isolated-lab').exists():
        sys.exit('Use cargo test for deterministic checks or lan-recovery.sh for live checks')
    start = exits()
    strategy('set', '', 'failover')
    strategy('tick', 'down')
    assert exits() == start
    reset()
    strategy('tick', 'down')
    after = exits()
    assert after[''] != start[''] and dict(after, **{'': start['']}) == start
    print('live backup exit verified, independent lanes intact')
    reset(release=True)
    strategy('tick', 'ok')
    reset()
    strategy('tick', 'ok')
    assert exits() == start
    strategy('set', '', 'manual')
    print('live failback verified')
