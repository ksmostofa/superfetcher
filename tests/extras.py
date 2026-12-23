#!/usr/bin/env python3
"""Pages full of links, folders for each kind, unpacking, and streams with and without a lock, whole and live."""
import functools, http.server, os, pathlib, signal, subprocess, sys, tempfile, threading, time, zipfile
me, d = str(pathlib.Path(sys.argv[1]).resolve()), pathlib.Path(tempfile.mkdtemp())
web, out = d / 'web', d / 'out'
(web / 'files').mkdir(parents=True); out.mkdir()
os.environ.update(HOME=str(d), XDG_DATA_HOME=str(d / 'data'))
started = time.monotonic()
live = lambda: 3 + int(time.monotonic() - started)


class H(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        if self.path == '/live/index.m3u8':
            n = live()
            b = ('#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:%d\n' % (n - 3) + ''.join(f'#EXTINF:1,\n{i}.ts\n' for i in range(n - 3, n)) + ('#EXT-X-ENDLIST\n' if n > 9 else '')).encode()
        elif self.path.startswith('/live/'):
            b = b'%06d' % int(self.path[6:-3]) * 1000
        else: return super().do_GET()
        self.send_response(200); self.send_header('Content-Length', str(len(b))); self.end_headers(); self.wfile.write(b)
    def log_message(self, *a): pass


http.server.ThreadingHTTPServer.handle_error = lambda *a: None  # clients that hang up are part of this
s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(H, directory=web))
threading.Thread(target=s.serve_forever, daemon=True).start()
at = f'http://127.0.0.1:{s.server_port}'
run = lambda *a: subprocess.run([me, '-q', '-d', out, *a], capture_output=True, text=True)
names = lambda: sorted(str(p.relative_to(out)) for p in out.rglob('*') if p.is_file())
def ok(what, yes, *more):
    print('ok   ' if yes else 'FAIL ', what, *([] if yes else more))
    if not yes: sys.exit(1)
def clear(): subprocess.run(['rm', '-r', out]); out.mkdir()

for n in ('a.pdf', 'b.pdf', 'c.zip', 'song.mp3'): (web / 'files' / n).write_bytes(os.urandom(3000))
with zipfile.ZipFile(web / 'files/c.zip', 'w') as z: z.writestr('c/inside.txt', 'hello'); z.writestr('c/more/x', 'y')
(web / 'page.html').write_text('<a href="files/a.pdf">A</a> <a href=/files/b.pdf>B</a> <a href="files/c.zip">C</a> <a href="files/song.mp3">D</a> <a href="page2.html">next</a>')
r = run('--grab', '--only', '*.pdf', at + '/page.html'); ok('only the PDFs of a page', names() == ['a.pdf', 'b.pdf'], names(), r)
clear(); r = run('--grab', '--sort', '--unpack', at + '/page.html')
ok('all files of a page, in folders, unpacked', names() == ['Archives/c.zip', 'Archives/c/inside.txt', 'Archives/c/more/x', 'Documents/a.pdf', 'Documents/b.pdf', 'Music/song.mp3'], names(), r)

clear(); (web / 'film').mkdir(); parts = [os.urandom(188 * 3000 + i) for i in range(20)]
for i, p in enumerate(parts): (web / f'film/{i}.bin').write_bytes(p)
(web / 'film/low.m3u8').write_text('#EXTM3U\n#EXTINF:4,\nnothing.bin\n#EXT-X-ENDLIST\n')
(web / 'film/high.m3u8').write_text('#EXTM3U\n#EXT-X-TARGETDURATION:4\n' + ''.join(f'#EXTINF:4,\n{i}.bin\n' for i in range(20)) + '#EXT-X-ENDLIST\n')
(web / 'film/master.m3u8').write_text('#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=640x360\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=9,RESOLUTION=1920x1080\nhigh.m3u8\n')
r = run(at + '/film/master.m3u8'); ok('a stream, in order', (out / 'film.ts').read_bytes() == b''.join(parts), names(), r)

clear(); (web / 'locked').mkdir(); key, iv = os.urandom(16), os.urandom(16); (web / 'locked/key').write_bytes(key)
for i, p in enumerate(parts):
    v = iv if i < 10 else i.to_bytes(16, 'big')
    (web / f'locked/{i}.ts').write_bytes(subprocess.run(['openssl', 'enc', '-aes-128-cbc', '-K', key.hex(), '-iv', v.hex()], input=p, capture_output=True).stdout)
(web / 'locked/show.m3u8').write_text('#EXTM3U\n' + f'#EXT-X-KEY:METHOD=AES-128,URI="key",IV=0x{iv.hex()}\n' + ''.join(('#EXT-X-KEY:METHOD=AES-128,URI="key"\n' if i == 10 else '') + f'#EXTINF:4,\n{i}.ts\n' for i in range(20)) + '#EXT-X-ENDLIST\n')
r = run(at + '/locked/show.m3u8'); ok('a locked one with an open key', names() == ['show.ts'] and (out / 'show.ts').read_bytes() == b''.join(parts), names(), r)

clear(); p = subprocess.Popen([me, '-q', '--limit', '3M', '-d', out, at + '/film/high.m3u8']); time.sleep(2); p.send_signal(signal.SIGINT); p.wait(20)
r = subprocess.run([me, '--json', '-d', out, at + '/film/high.m3u8'], capture_output=True, text=True)
import json; done = json.loads(r.stdout.splitlines()[-1])
ok('goes on after a pause', (out / 'high.ts').read_bytes() == b''.join(parts) and done['network_bytes'] < sum(map(len, parts)) * .9, done)

clear(); env = dict(os.environ, SUPERFETCHER_DOWNLOADS=str(out), SUPERFETCHER_FOLLOW_SECONDS='1', SUPERFETCHER_SILENT='1')
app = subprocess.Popen([me, 'app', '--no-open'], env=env, stdout=subprocess.DEVNULL); time.sleep(1)
item = lambda n: f'<item><title>Show {n}</title><enclosure url="/files/{n}"/></item>'
(web / 'feed.xml').write_text('<rss><channel>' + item('a.pdf') + '</channel></rss>')
r = subprocess.run([me, 'follow', at + '/feed.xml', '--only', '*.pdf'], env=env, capture_output=True, text=True); time.sleep(2.5)
before = names(); (web / 'feed.xml').write_text('<rss><channel>' + item('b.pdf') + item('song.mp3') + item('a.pdf') + '</channel></rss>'); time.sleep(4)
ok('only what is new in a feed', before == [] and names() == ['b.pdf'], before, names(), r)
r = subprocess.run([me, 'follow', '--stop', at + '/feed.xml'], env=env, capture_output=True, text=True); r = subprocess.run([me, 'follow'], env=env, capture_output=True, text=True)
ok('stops following', 'Nothing' in r.stdout, r); app.terminate(); app.wait()

clear(); started = time.monotonic(); r = run(at + '/live/index.m3u8'); b = (out / 'live.ts').read_bytes()
got = [int(b[i:i + 6]) for i in range(0, len(b), 6000)]
ok('a live one until it ends', got == list(range(got[0], got[0] + len(got))) and len(got) >= 9, got, r)
subprocess.run(['rm', '-r', d])
