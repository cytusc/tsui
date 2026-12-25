"""Run inside the isolated gateway namespace via n1-gateway.sh only."""
import fcntl
import json
import os
import pty
import select
import signal
import struct
import sys
import termios
import time
import tomllib
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit
from urllib.request import build_opener, ProxyHandler

CONTROL = '127.0.0.1:19349'
SOURCE = 'http://127.0.0.1:19350/sub'


def serve(path):
    nodes = tomllib.loads(Path(path).read_text())['nodes']
    assert len(nodes) == 3
    endpoints = [urlsplit(n) for n in nodes]
    assert all(u.scheme == 'tsubasa' and u.hostname and u.fragment for u in endpoints)
    names = [unquote(u.fragment) for u in endpoints]
    assert len(set(names)) == 3
    Path('initial.ip').write_text(endpoints[0].hostname)
    Path('selected.ip').write_text(endpoints[-1].hostname)
    Path('selected.name').write_text(names[-1])
    Path('test.toml').write_text(f'''nodes = {json.dumps(nodes[:1])}
active = {json.dumps(names[0], ensure_ascii=False)}
control = "{CONTROL}"
tun = "yamabiko0"
tun-addr = "10.9.0.2/24"
tun-mtu = 1380
dns = []
[fec]
enabled = true
[route]
china-direct = true
[names]
remember = false
[gateway]
enabled = true
lan = ["172.29.239.0/30"]
''')

    class Source(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            if self.path != '/sub':
                self.send_error(404)
                return
            if Path('fail').exists():
                self.send_error(500)
                return
            end = 3 if Path('update').exists() else 2
            body = '\n'.join(nodes[1:end]).encode()
            self.send_response(200)
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with HTTPServer(('127.0.0.1', 19350), Source) as http:
        Path('ready').touch()
        http.serve_forever()


def get(path):
    with build_opener(ProxyHandler({})).open(f'http://{CONTROL}/{path}', timeout=4) as r:
        return json.load(r)


def terminal(binary, action):
    pid, fd = pty.fork()
    if not pid:
        os.environ['TERM'] = 'xterm-256color'
        os.execv(binary, [binary, '--control', CONTROL])
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 96, 0, 0))

    def keys(s, duration=.25):
        os.write(fd, s.encode())
        deadline = time.monotonic() + duration
        output = bytearray()
        while time.monotonic() < deadline:
            if select.select([fd], [], [], .05)[0]:
                try:
                    output.extend(os.read(fd, 65536))
                except OSError:
                    break
        return output.decode(errors='ignore')

    try:
        keys('', .6)
        if action == 'import':
            keys('5a')
            keys('\033[200~' + SOURCE + '\033[201~')
            keys('\r')
            keys('y', 1.5)
            assert get('subscription')['nodes'] == 1, 'initial provider import failed'
            print('Rust TUI: added one subscription node')
            Path('update').touch()
            keys('u', 1.5)
            assert get('subscription')['nodes'] == 2, 'provider refresh failed'
            saved = tomllib.loads(Path('test.toml').read_text())
            assert len(saved['nodes']) == 3 and saved['gateway']['enabled']
            assert saved['route']['china-direct'] and saved['gateway']['lan'] == ['172.29.239.0/30']
            print('Rust TUI: updated to two subscription nodes, kept manual node and gateway')
            before = Path('test.toml').read_bytes()
            Path('fail').touch()
            error = keys('u', 1.5)
            assert 'HTTP 500' in error, 'missing upstream failure indication'
            assert Path('test.toml').read_bytes() == before
            print('Rust TUI: provider HTTP 500 reported, config unchanged')
            keys('4', .5)
            keys('a192.0.2.0/24\ry', 1)
            assert '192.0.2.0/24' in get('config/fields')['direct']
            keys('ggjjdy', 1)
            assert not get('config/fields')['direct']
            keys('6', .5)
            keys('jjj\r1360\ry', 1)
            assert get('config/fields')['tun_mtu'] == 1360
            keys('1mG\ry', 1)
            assert not get('config/fields')['china_direct']
            keys('m\ry', 1)
            restored = tomllib.loads(Path('test.toml').read_text())
            assert restored['route']['china-direct'] and restored['gateway']['enabled']
            assert restored['nodes'] == saved['nodes'] and restored['subscription'] == saved['subscription']
            print('Rust TUI: CIDR add/remove, TUN MTU and mode changes preserved nodes and subscription')
        else:
            target = Path('selected.name').read_text()
            picker = keys('\r', 7)
            assert target in picker, 'new node missing from picker'
            keys('G\r', 1)
            for _ in range(25):
                if get('status')['active'] == target:
                    print('Rust TUI: switched to newly imported node')
                    break
                keys('', .5)
            else:
                raise RuntimeError('switch did not become active')
        keys('q')
    finally:
        os.close(fd)
        if not os.waitpid(pid, os.WNOHANG)[0]:
            os.kill(pid, signal.SIGTERM)
            os.waitpid(pid, 0)


if __name__ == '__main__':
    operation, arg = sys.argv[1:]
    if operation == 'serve':
        serve(arg)
    elif operation in ('import', 'switch'):
        terminal(arg, operation)
