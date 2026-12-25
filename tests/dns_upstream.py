#!/usr/bin/env python3
"""Check TCP/UDP filtering against a loopback-only upstream. Configuration tests live in src/host/dns.rs."""
import json
import socketserver
import struct
import subprocess
import sys
import threading
import time



class Filter(socketserver.BaseRequestHandler):
    def handle(self):
        udp = isinstance(self.request, tuple)
        if udp:
            query, sock = self.request
        else:
            stream = self.request.makefile('rb')
            query = stream.read(int.from_bytes(stream.read(2), 'big'))
        question = query[12:query.index(b'\0', 12) + 5]
        address = bytes([0, 0, 0, 0]) if b'blocked' in question else bytes([192, 168, 1, 50])
        answer = (query[:2] + struct.pack('!5H', 0x8180, 1, 1, 0, 0) + question +
                  struct.pack('!HHHIH', 0xc00c, 1, 1, 60, 4) + address)
        if udp:
            sock.sendto(answer, self.client_address)
        else:
            self.request.sendall(len(answer).to_bytes(2, 'big') + answer)


def run():
    with socketserver.TCPServer(('127.0.0.1', 0), Filter) as tcp, \
            socketserver.UDPServer(tcp.server_address, Filter) as udp:
        for server in (tcp, udp):
            threading.Thread(target=server.serve_forever, daemon=True).start()
        address = f'127.0.0.1:{tcp.server_address[1]}'
        config = dict(AdGuard=address, Listen='127.0.0.1:15354',
                      Client='127.0.0.1', Tunnel='127.0.0.1:1')
        with subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, text=True) as relay:
            try:
                relay.stdin.write(json.dumps(config) + '\n')
                relay.stdin.close()
                time.sleep(.3)
                assert relay.poll() is None
                for mode in ('+tcp', '+notcp'):
                    for name, expect in [('blocked.example', '0.0.0.0'), ('nas.lan', '192.168.1.50')]:
                        ans = subprocess.check_output(['dig', mode, '@127.0.0.1', '-p15354',
                                                       '+time=3', '+tries=1', '+short', name], text=True)
                        assert ans.strip() == expect, (name, ans)
            finally:
                relay.terminate()
        for server in (tcp, udp):
            server.shutdown()
    print('custom TCP/UDP filtering and local DNS OK')


if __name__ == '__main__':
    run()
