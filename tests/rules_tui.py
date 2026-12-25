"""Exercise rule editing only inside tests/lanes.sh's disposable instance."""
import fcntl
import os
import pty
import re
import select
import struct
import sys
import termios
import time
import tomllib
from pathlib import Path

config = Path('test.toml')
assert config.resolve().parent == Path(os.environ['TMPDIR'])
assert os.readlink('/proc/self/ns/net') != os.readlink('/proc/1/ns/net')
original = tomllib.loads(config.read_text())
assert 'suffix,www.cloudflare.com,github' in original['route']['rules']
pid, fd = pty.fork()
if not pid:
    os.execl(sys.argv[1], sys.argv[1], '--control', '127.0.0.1:19349')
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 30, 106, 0, 0))


def step(keys, seconds=.25):
    os.write(fd, keys.encode())
    end = time.monotonic() + seconds
    data = bytearray()
    while time.monotonic() < end:
        if select.select([fd], [], [], .05)[0]:
            try:
                data += os.read(fd, 65536)
            except OSError:
                break
    return re.sub(r'\x1b\[[0-9;?]*[a-zA-Z]', '', data.decode(errors='ignore'))


try:
    home = step('', 1.4)
    for label in ('流媒体', '社交', '游戏', 'GitHub', '出口共'):
        assert label in home, label
    step('2', .7)
    decisions = step('D', .6)
    assert 'www.cloudflare.com' in decisions
    step('/www.cloudflare.com\r')
    step('\r')
    step('nwork\r')
    step('y', 1)
    changed = tomllib.loads(config.read_text())
    assert changed['lanes']['work'] == changed['active']
    step('sexample.org,work\r')
    step('y', 1)
    changed = tomllib.loads(config.read_text())
    assert 'suffix,example.org,work' in changed['route']['rules']
    assert changed['nodes'] == original['nodes']
    assert changed['lanes']['github'] == original['lanes']['github']
    print('DNS decision jump, custom group, domain save OK')
finally:
    step('q')
    os.close(fd)
    os.waitpid(pid, 0)
