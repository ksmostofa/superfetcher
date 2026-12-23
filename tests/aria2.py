#!/usr/bin/env python3
"""Drives the app with aria2p, a client written for aria2 by others.  tests/aria2.py BIN  (pip install aria2p)"""
import functools, http.server, json, os, pathlib, subprocess, sys, tempfile, threading, time, urllib.request
import aria2p
me, d = str(pathlib.Path(sys.argv[1]).resolve()), pathlib.Path(tempfile.mkdtemp())
os.environ.update(HOME=str(d), XDG_DATA_HOME=str(d / 'data'), SUPERFETCHER_DOWNLOADS=str(d / 'out'), SUPERFETCHER_SILENT='1', SUPERFETCHER_ARIA2_PORT='16800')
(d / 'web').mkdir(); body = os.urandom(3_000_000); seen = []


class H(http.server.SimpleHTTPRequestHandler):
    def do_GET(self): seen.append((self.path, self.headers.get('X-Try'), self.headers.get('Referer'))); super().do_GET()
    def log_message(self, *a): pass


http.server.ThreadingHTTPServer.handle_error = lambda *a: None  # clients that hang up are part of this


(d / 'web/a.bin').write_bytes(body)
s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(H, directory=d / 'web'))
threading.Thread(target=s.serve_forever, daemon=True).start()
at = f'http://127.0.0.1:{s.server_port}/a.bin'
def ok(what, yes, *more):
    print('ok   ' if yes else 'FAIL ', what, *([] if yes else more))
    if not yes: app.kill(); sys.exit(1)
app = subprocess.Popen([me, 'app', '--no-open'], stdout=subprocess.DEVNULL); time.sleep(1)
secret = json.loads(subprocess.run([me, 'set', '--json', 'aria2', 'on'], capture_output=True, text=True).stdout)['aria2'].split()[-1]
a = aria2p.API(aria2p.Client(host='http://127.0.0.1', port=16800, secret=secret))
bad = aria2p.API(aria2p.Client(host='http://127.0.0.1', port=16800, secret=''))
try: bad.get_downloads(); ok('nobody gets in without the secret', False)
except Exception as e: ok('nobody gets in without the secret', 'Unauthorized' in str(e), e)
x = a.add_uris([at], options={'dir': str(d / 'there'), 'out': '../../other.bin', 'header': 'X-Try: yes', 'referer': 'http://from.example/'})
for _ in range(100):
    x = a.get_download(x.gid)
    if x.is_complete or x.has_failed: break
    time.sleep(.1)
ok('a file with its own folder, name and headers', x.is_complete and (d / 'there/other.bin').read_bytes() == body and (seen[0][1:] == ('yes', 'http://from.example/')), x._struct, seen)
y = a.add_uris([at], options={'pause': 'true'}); ok('waits when told to', a.get_download(y.gid).is_paused)
y.resume()
for _ in range(100):
    if a.get_download(y.gid).is_complete: break
    time.sleep(.1)
ok('goes on', (d / 'out/a.bin').read_bytes() == body)
ok('the list', len(a.get_downloads()) == 2 and a.get_stats().num_stopped == 2)
a.set_global_options({'max-overall-download-limit': '2M'}); ok('the speed limit', int(a.get_global_options().max_overall_download_limit) > 1_900_000)
a.remove([y]); ok('removes; the file stays', len(a.get_downloads()) == 1 and (d / 'out/a.bin').exists())
subprocess.run([me, 'set', 'aria2', 'off'], stdout=subprocess.DEVNULL); time.sleep(.3)
try: urllib.request.urlopen('http://127.0.0.1:16800/jsonrpc', timeout=15); shut = False; why = 'answered'
except OSError as e: shut, why = 'refused' in str(e), e  # Windows takes two seconds to say so
ok('closes', shut, why)
app.kill(); subprocess.run(['rm', '-r', d])
