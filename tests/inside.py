#!/usr/bin/env python3
"""Some files out of a ZIP on a server: only those parts, right to the last byte, and nothing outside our folder."""
import http.server, io, json, os, pathlib, random, re, subprocess, sys, tempfile, threading, time, urllib.error, urllib.request, zipfile
me, d = str(pathlib.Path(sys.argv[1]).resolve()), pathlib.Path(tempfile.mkdtemp())
web, out = d / 'web', d / 'out'
for x in (web, out): x.mkdir()
sent, SLOW, RANGES = [0], 0, True


class H(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def do_GET(self):
        p = web / self.path.split('?')[0].strip('/')
        if not p.is_file(): self.send_response(404); self.send_header('Content-Length', '0'); self.end_headers(); return
        size = p.stat().st_size; a, z = 0, size; r = RANGES and re.match(r'bytes=(\d+)-(\d*)', self.headers.get('Range', ''))
        if r: a, z = int(r[1]), min(int(r[2] or z), z - 1) + 1
        self.send_response(206 if r else 200); self.send_header('Content-Length', str(z - a)); self.send_header('ETag', f'"{p.name}{p.stat().st_mtime_ns}"')
        if r: self.send_header('Content-Range', f'bytes {a}-{z - 1}/{size}')
        self.end_headers()
        with open(p, 'rb') as f:
            f.seek(a); due = time.time()
            while a < z:
                b = f.read(min(z - a, 16_000)); self.wfile.write(b); a += len(b); sent[0] += len(b)
                if SLOW: due = max(due, time.time() - .2) + len(b) / SLOW; time.sleep(max(due - time.time(), 0))
    def log_message(self, *a): pass


http.server.ThreadingHTTPServer.handle_error = lambda *a: None
threading.Timer(300, lambda: (print('FAIL  it hangs', flush=True), os._exit(1))).start()
s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H); threading.Thread(target=s.serve_forever, daemon=True).start()
at, app = f'http://127.0.0.1:{s.server_port}', None
def ok(what, yes, *more):
    print('ok   ' if yes else 'FAIL ', what, *([] if yes else more), flush=True)
    if not yes: app and app.kill(); os._exit(1)

rnd = random.Random(1); noise = lambda n: rnd.randbytes(n)
words = b' '.join(rnd.choice([b'dog', b'ball', b'throw', b'fetch']) for _ in range(400_000))
files = {'box/read me.txt': b'hello\n', 'box/words.txt': words, 'box/film.bin': noise(9_000_000), 'box/deep/é.pdf': noise(700_000), 'box/deep/two.pdf': noise(300_000), 'box/empty': b'', 'box/more.bin': noise(12_000_000)}
def make(name, pack=zipfile.ZIP_DEFLATED, front=b'', files=files, **k):
    b = io.BytesIO(); b.write(front)
    with zipfile.ZipFile(b, 'a' if front else 'w', pack) as z:
        for n, c in files.items():
            with z.open(zipfile.ZipInfo(n) if pack == 0 else n, 'w', **k) as f: f.write(c)
    (web / name).write_bytes(b.getvalue()); return b.getvalue()
make('box.zip')
os.environ.update(HOME=str(d), XDG_DATA_HOME=str(d / 'data'), LOCALAPPDATA=str(d / 'data'), SUPERFETCHER_DOWNLOADS=str(out), SUPERFETCHER_SILENT='1')
run = lambda *a: subprocess.run([me, *a, '-d', str(out)], capture_output=True, text=True, encoding='utf-8')
clean = lambda: [p.name for p in out.iterdir() if p.name.startswith('.')] == []

sent[0] = 0; r = run(at + '/box.zip', '--only', '*.txt'); ok('two files by name', r.returncode == 0 and (out / 'box/read me.txt').read_bytes() == b'hello\n' and (out / 'box/words.txt').read_bytes() == words, r)
ok('and only them', sorted(p.name for p in (out / 'box').rglob('*')) == ['read me.txt', 'words.txt'] and clean(), list(out.rglob('*')))
ok('without fetching the rest', sent[0] < 3_000_000, sent)
r = run(at + '/box.zip', '--only', '4'); ok('one file, by number, comes as itself', r.returncode == 0 and (out / 'é.pdf').read_bytes() == files['box/deep/é.pdf'], r, list(out.rglob('*')))
r = run(at + '/box.zip', '--only', '5-7'); ok('several, an empty one too', r.returncode == 0 and all((out / 'box-1' / n[4:]).read_bytes() == files[n] for n in list(files)[4:]), r, list(out.rglob('*')))
r = run(at + '/box.zip', '--only', '?'); ok('the list', r.returncode == 2 and '3  box/film.bin' in r.stderr and '7  box/more.bin' in r.stderr, r)
big = make('big.zip', files={'a.bin': files['box/film.bin'], 'b.txt': words}, force_zip64=True)
# Python writes the long form of the end only past 4 GB. This is what that looks like.
end = big.rindex(b'PK\x05\x06'); size, start = (int.from_bytes(big[end + i:end + i + 4], 'little') for i in (12, 16)); n8 = lambda n: n.to_bytes(8, 'little')
(web / 'big.zip').write_bytes(big[:end] + b'PK\x06\x06' + n8(44) + b'\x2d\0\x2d\0' + bytes(8) + n8(2) * 2 + n8(size) + n8(start) + b'PK\x06\x07' + bytes(4) + n8(end) + b'\1\0\0\0' + b'PK\x05\x06' + bytes(4) + b'\xff' * 12 + b'\0\0')
r = run(at + '/big.zip', '--only', 'b.txt'); ok('the kind for very big ones', r.returncode == 0 and (out / 'b.txt').read_bytes() == words, r)
make('self.zip', front=b'#!/bin/sh\n' + noise(5000)); r = run(at + '/self.zip', '--only', 'words.txt'); ok('with a program in front', r.returncode == 0 and (out / 'words.txt').read_bytes() == words, r)
make('evil.zip', files={'../../up.txt': b'1', '/etc/abs.txt': b'2', 'a\\..\\..\\back.txt': b'3'}); r = run(at + '/evil.zip', '--only', '*')
ok('nothing lands outside', r.returncode == 0 and not (d / 'up.txt').exists() and not list(d.glob('*.txt')) and {p.name for p in (out / 'evil').rglob('*.txt')} == {'up.txt', 'abs.txt', 'back.txt'}, r, list(out.rglob('*')))
b = bytearray(make('bad.zip', pack=0)); b[b.index(files['box/film.bin'][:64]) + 4_000_000] ^= 1; (web / 'bad.zip').write_bytes(b)
r = run(at + '/bad.zip', '--only', '*film*'); ok('a damaged one is refused', r.returncode == 4 and 'damaged' in r.stderr and not (out / 'film.bin').exists() and clean(), r, list(out.iterdir()))
b = bytearray(make('locked.zip', files={'x': b'secret'})); b[b.index(b'PK\1\2') + 8] |= 1; (web / 'locked.zip').write_bytes(b)
r = run(at + '/locked.zip', '--only', 'x'); ok('a locked one says so', r.returncode == 2 and 'password' in r.stderr, r)
RANGES = False; r = run(at + '/box.zip', '--only', '1'); ok('a server that only gives all of it', r.returncode == 3 or r.returncode != 0 and 'whole ZIP' in r.stderr, r); RANGES = True

# Stopped halfway, it goes on.
SLOW = 500_000; sent[0] = 0
p = subprocess.Popen([me, '--json', '--child', '--only', '7', '-c', '4', '-d', str(out), at + '/box.zip'], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
for l in p.stdout:
    if json.loads(l).get('done', 0) > 4_000_000: break
p.stdin.close(); p.stdout.read(); p.wait(); SLOW = 0
r = run(at + '/box.zip', '--only', '7'); ok('goes on where it stopped', p.returncode == 130 and r.returncode == 0 and (out / 'more.bin').read_bytes() == files['box/more.bin'] and sent[0] < 15_000_000, p.returncode, r, sent)

# In the app: the whole ZIP is on its way, then only some of it is wanted.
SLOW = 300_000
app = subprocess.Popen([me, 'app', '--no-open'], stdout=subprocess.PIPE, text=True); door, token = app.stdout.readline().strip().split('/#')
def api(p, body=None): return json.load(urllib.request.urlopen(urllib.request.Request(f'{door}/api/{p}', json.dumps(body).encode() if body is not None else None, {'X-Token': token}), timeout=60))
item = lambda id: next(i for i in api('state')['items'] if i['id'] == id)
def wait(id):
    for _ in range(600):
        i = item(id)
        if i['state'] in ('done', 'failed'): return i
        time.sleep(.1)
    return i
id = api('add', {'urls': [at + '/box.zip?2']})['id']; time.sleep(1)
l = api('inside', {'id': id})['files']; ok('the app shows what is in it', [f['name'] for f in l] == list(files) and l[2]['size'] == 9_000_000, l)
api('only', {'id': id, 'files': [1, 2, 4, 5]}); i = wait(id); at2 = pathlib.Path(i.get('path', '/'))
ok('and gets only what was ticked', i['state'] == 'done' and i['only'] == '1-2,4-5' and all((at2 / n[4:]).read_bytes() == files[n] for n in ('box/words.txt', 'box/deep/é.pdf')) and not (at2 / 'film.bin').exists(), i)
SLOW = 0; cli = lambda *a: subprocess.run([me, *a], capture_output=True, text=True, encoding='utf-8')
r = cli('add', '--json', '--only', '*two.pdf', at + '/box.zip?3'); i = wait(json.loads(r.stdout)['id']); ok('from the command line, into the app', i['state'] == 'done' and pathlib.Path(i['path']).read_bytes() == files['box/deep/two.pdf'], r, i)
ok('no crumbs', clean(), list(out.iterdir())); app.kill(); os._exit(0)
