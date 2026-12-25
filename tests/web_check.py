"""Exercise the Web bridge against the Yamabiko HTTP contract without a tunnel."""
import contextlib
import http.client
import http.server
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import threading
import tomllib


class Kernel(http.server.BaseHTTPRequestHandler):
    config = ('password = "fixture-private"\nmtu = 1452\nactive = "local"\n'
              '[route]\ndomestic = "cn"\nchina-direct = false\n')
    modern_domestic = True
    names_warn = False

    def log_message(self, *_):
        pass

    def reply(self, status, value):
        body = value.encode() if isinstance(value, str) else json.dumps(value).encode()
        self.send_response(status)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        cfg = tomllib.loads(type(self).config)
        route = cfg.get('route', {})
        fields = {'mtu': cfg['mtu'], 'password': cfg['password'], 'nodes': ['tsubasa://private'],
                  'node_specs': [{'name': 'local'}], 'tun_addr': '10.9.0.2/24'}
        legacy = route.get('china-direct', True)
        if type(self).modern_domestic:
            fields['domestic'] = route.get('domestic', 'cn' if legacy else 'none')
        else:
            fields['china_direct'] = legacy
        responses = {
            '/status': {'version': '310.29', 'active': 'local', 'stats': {'bytes_down': 42}},
            '/connections': [],
            '/names': {'enabled': False},
            '/config': type(self).config,
            '/config/fields': fields,
            '/subscription': {'url': 'https://fixture.invalid/private', 'nodes': 1, 'updated': 'now'},
            '/nodes': [{'name': 'local', 'ok': True, 'rtt_ms': 12}],
            '/logs?after=4': {'last': 5, 'lines': [{'n': 5, 'text': 'online'}]},
        }
        if self.path in responses:
            self.reply(200, responses[self.path])
        else:
            self.reply(404, 'missing')

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get('Content-Length', '0'))).decode()
        if self.path == '/config':
            type(self).config = body
            if type(self).names_warn:
                self.reply(200, 'saved; the rules about names were NOT applied: bad rule')
            else:
                self.reply(200, 'saved')
        elif self.path == '/switch?exit=local':
            self.reply(202, 'restart required')
        elif self.path == '/subscription' and body in ('', 'https://fixture.invalid/sub'):
            self.reply(200, '1 nodes from the subscription, 1 in all (0 before)')
        else:
            self.reply(400, 'invalid')


def check(binary, workdir):
    kernel = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Kernel)
    worker = threading.Thread(target=kernel.serve_forever, daemon=True)
    with kernel, contextlib.ExitStack() as cleanup:
        worker.start()
        cleanup.callback(kernel.shutdown)
        with subprocess.Popen([str(binary), '--control', f'127.0.0.1:{kernel.server_port}',
                               'web', str(workdir), '0'], stdout=subprocess.PIPE,
                              text=True, encoding='utf-8') as web:
            try:
                address = re.fullmatch(r'TSUI Web http://127\.0\.0\.1:(\d+)\s*', web.stdout.readline())
                assert address, 'Web bridge failed to announce its loopback address'
                port = int(address[1])
                panel = {'X-TSUI': 'panel', 'Content-Type': 'application/json'}

                def request(path, body=None, headers=None, expected=200, method=None):
                    with contextlib.closing(http.client.HTTPConnection('127.0.0.1', port, timeout=5)) as conn:
                        conn.request(method or ('GET' if body is None else 'POST'), path,
                                     None if body is None else json.dumps(body), headers or {})
                        response = conn.getresponse()
                        data = response.read()
                        assert response.status == expected, (path, response.status, data)
                        if response.getheader('Content-Type', '').startswith('application/json'):
                            return json.loads(data)
                        return data

                assert request('/') == b'<html>TSUI panel</html>'
                assert request('/assets/main.js') == b'console.log("TSUI")'
                request('/', headers={'Host': 'other.invalid'}, expected=403)
                request('/../secret', expected=404)
                assert request('/api/status')['version'] == '310.29'
                assert request('/api/connections') == []
                assert request('/api/names') == {'enabled': False}
                assert request('/api/nodes')[0]['rtt_ms'] == 12
                update = request('/api/update')
                assert update['current']
                assert update['platform'] in ('windows-x64', 'linux-arm64', 'unsupported'), update
                assert update['candidate'] is None and update['task'] is None, update
                request('/api/update/check', {}, expected=403)
                request('/api/update/install', {}, panel, expected=400)
                request('/api/update/cancel', {}, panel, expected=400)
                request('/api/update/cancel', {'task_id': 'missing'}, panel, expected=409)
                assert request('/api/logs?since=4')['last'] == 5
                fields = request('/api/fields')
                assert fields['mtu'] == 1452 and fields['supports_lanes'] is True
                assert not any(key in fields for key in ('password', 'nodes', 'node_specs'))
                assert request('/api/provider') == {'configured': True, 'nodes': 1, 'updated': 'now'}
                request('/api/config', expected=502)
                request('/api/field', {'field': 'mtu', 'value': '1270'}, expected=403)
                request('/api/field', {'field': 'mtu', 'value': 'bogus'}, panel, expected=400)
                assert 'mtu = 1452' in Kernel.config
                assert request('/api/field', {'field': 'mtu', 'value': '1270'}, panel)['ok']
                assert 'mtu = 1270' in Kernel.config and 'password = "fixture-private"' in Kernel.config
                original = Kernel.config
                request('/api/fields', {'fields': [
                    {'field': 'mtu', 'value': '1400'},
                    {'field': 'tun_mtu', 'value': 'bad'},
                ]}, panel, expected=400)
                assert Kernel.config == original
                batch = request('/api/fields', {'fields': [
                    {'field': 'mtu', 'value': '1400'},
                    {'field': 'tun_mtu', 'value': '1380'},
                ]}, panel)
                assert batch['ok'] and 'apply_error' in batch
                config = tomllib.loads(Kernel.config)
                assert config['mtu'] == 1400 and config['tun-mtu'] == 1380
                unchanged = request('/api/field', {'field': 'mtu', 'value': '1400'}, panel)
                assert unchanged['ok'] and 'apply_error' not in unchanged, unchanged
                assert request('/api/apply') is None
                assert request('/api/switch', {'exit': 'local'}, panel) == {'restart': True}
                assert request('/api/subscribe', {'url': 'https://fixture.invalid/sub'}, panel)['nodes'] == 1
                assert request('/api/subscribe', {'url': ''}, panel)['nodes'] == 1
                assert request('/api/reload', {}, panel)['ok']
                preview = request('/api/preview?addr=www.example.org')
                assert preview['target'] == 'proxy' and '未命中' in preview['rule'], preview
                request('/api/preview?addr=', expected=502)
                request('/api/field', {'field': 'window', 'value': '1200'}, panel, expected=400)
                assert request('/api/field', {'field': 'window', 'value': '1200-1300'}, panel)['ok']
                request('/api/field', {'field': 'max_rate', 'value': '30MB'}, panel, expected=400)
                assert request('/api/field', {'field': 'max_rate', 'value': '30M'}, panel)['ok']
                Kernel.names_warn = True
                warning = request('/api/fields', {'fields': [{'field': 'mtu', 'value': '1280'}]}, panel)
                assert warning['ok'] and '名称规则未生效' in warning['warning'], warning
                assert 'apply_error' in warning and tomllib.loads(Kernel.config)['mtu'] == 1280, warning
                reload_warning = request('/api/reload', {}, panel)
                assert reload_warning['ok'] and '名称规则未生效' in reload_warning['warning'], reload_warning
                Kernel.names_warn = False
                assert request('/api/field', {'field': 'mtu', 'value': '1452'}, panel)['ok']

                assert request('/api/fields')['china_direct'] is True
                for enabled, country in ((False, 'none'), (True, 'cn')):
                    assert request('/api/field', {'field': 'china_direct', 'value': enabled}, panel)['ok']
                    route = tomllib.loads(Kernel.config)['route']
                    assert route == {'domestic': country}, route
                    assert request('/api/fields')['china_direct'] is enabled
                assert request('/api/mode', {'mode': 'global'}, panel)['ok']
                assert request('/api/fields')['domestic'] == 'none'
                assert request('/api/mode', {'mode': 'rule'}, panel)['ok']
                assert request('/api/fields')['domestic'] == 'cn'
                assert request('/api/mode', {'mode': 'off'}, panel)['ok']
                saved_config = tomllib.loads(Kernel.config)
                if sys.platform == 'win32':
                    assert 'gateway' not in saved_config
                else:
                    assert saved_config['gateway']['enabled'] is False
                assert saved_config['route'] == {'domestic': 'none'}
                assert request('/api/mode', {'mode': 'rule'}, panel)['ok']
                assert request('/api/fields')['domestic'] == 'cn'

                Kernel.modern_domestic = False
                Kernel.config = Kernel.config.replace('domestic = "cn"', 'china-direct = false')
                assert request('/api/fields')['china_direct'] is False
                assert request('/api/field', {'field': 'china_direct', 'value': True}, panel)['ok']
                assert tomllib.loads(Kernel.config)['route'] == {'china-direct': True}
                assert request('/api/fields')['china_direct'] is True
                hot = request('/api/entry', {'kind': 'direct', 'value': '203.0.113.0/24'}, panel)
                assert hot['ok'] and 'restart_from' not in hot and 'apply_error' not in hot, hot
                assert '203.0.113.0/24' in Kernel.config
                request('/api/entry/remove', {'kind': 'direct', 'value': '203.0.113.0/24'}, panel)
            finally:
                web.terminate()
    print('Web bridge, subscriptions, and modern/legacy domestic routing checks passed')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as root, tempfile.TemporaryDirectory() as state:
        os.environ['TSU_UPDATE_STATE'] = state
        static = pathlib.Path(root)
        (static / 'assets').mkdir()
        (static / 'assets' / 'main.js').write_bytes(b'console.log("TSUI")')
        (static / 'index.html').write_bytes(b'<html>TSUI panel</html>')
        check(pathlib.Path(sys.argv[1]).resolve(), static)
