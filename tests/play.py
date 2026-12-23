#!/usr/bin/env python3
"""Watching while it downloads, and picture and sound that a site keeps apart. Needs ffmpeg."""
import http.server, json, os, pathlib, re, shutil, stat, subprocess, sys, tempfile, threading, time, urllib.request
me, d = str(pathlib.Path(sys.argv[1]).resolve()), pathlib.Path(tempfile.mkdtemp())
web, out, bin = d / 'web', d / 'out', d / 'bin'
for x in (web, out, bin): x.mkdir()
SLOW = 400_000  # bytes per second for each connection
LINE, gate, free = 1e9, threading.Lock(), [0.]  # and for all of them together


def pace(n, due):
    # By the clock: a Mac sleeps longer than it is asked to, and the next piece makes up for that
    with gate: now = time.time(); free[0] = max(free[0], now) + n / LINE; late = free[0] - now
    due = max(due, now - .2) + n / SLOW
    time.sleep(max(due - now, late, 0)); return due


class H(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def do_GET(self):
        p = web / self.path.split('?')[0].strip('/')
        if not p.is_file(): self.send_response(404); self.send_header('Content-Length', '0'); self.end_headers(); return
        b = p.read_bytes(); a, z = 0, len(b); r = re.match(r'bytes=(\d+)-(\d*)', self.headers.get('Range', ''))
        if r: a, z = int(r[1]), min(int(r[2] or z), z - 1) + 1
        self.send_response(206 if r else 200); self.send_header('Content-Length', str(z - a)); self.send_header('ETag', f'"{p.name}"')
        if r: self.send_header('Content-Range', f'bytes {a}-{z - 1}/{len(b)}')
        self.end_headers(); due = time.time()
        while a < z: n = min(z - a, 8_000); self.wfile.write(b[a:a + n]); a += n; due = pace(n, due)
    def log_message(self, *a): pass


http.server.ThreadingHTTPServer.handle_error = lambda *a: None
s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H); threading.Thread(target=s.serve_forever, daemon=True).start()
at = f'http://127.0.0.1:{s.server_port}'
def ok(what, yes, *more):
    print('ok   ' if yes else 'FAIL ', what, *([] if yes else more), flush=True)
    if not yes: app.kill(); sys.exit(1)

big = os.urandom(60_000_000); (web / 'film.mp4').write_bytes(big)
ff = lambda *a: subprocess.run(['ffmpeg', '-v', 'error', '-y', *a], check=True, cwd=d)
ff('-f', 'lavfi', '-i', 'testsrc2=s=1280x720:r=25:d=60', '-f', 'lavfi', '-i', 'sine=440:d=60', '-c:v', 'libx264', '-preset', 'ultrafast', '-b:v', '4M', '-bf', '2', '-g', '50', '-c:a', 'aac', 'whole.mp4')
apart = '+frag_keyframe+empty_moov+default_base_moof+dash+global_sidx'
ff('-i', 'whole.mp4', '-map', '0:v', '-c', 'copy', '-movflags', apart, 'web/v.mp4')
ff('-i', 'whole.mp4', '-map', '0:a', '-c', 'copy', '-movflags', apart.replace('frag_keyframe+', ''), '-frag_duration', '3000000', 'web/a.m4a')
ff('-f', 'lavfi', '-i', 'color=red:s=64x64:d=1', '-frames:v', '1', 'web/cover.jpg')
f = lambda n, ext, v, a, **k: {'format_id': n, 'url': f'{at}/{n}.{ext}', 'ext': ext, 'protocol': 'http', 'vcodec': v, 'acodec': a, 'http_headers': {}, 'filesize': (web / f'{n}.{ext}').stat().st_size, **k}
info = {'id': 'x', 'title': 'A/B: a test', 'channel': 'Somebody', 'upload_date': '20260102', 'webpage_url': 'https://youtu.be/x', 'duration': 60, 'thumbnails': [{'url': at + '/cover.jpg'}],
    'chapters': [{'start_time': 0, 'title': 'One'}, {'start_time': 30, 'title': 'Two'}], 'formats': [f('a', 'm4a', 'none', 'mp4a.40.2'), f('v', 'mp4', 'avc1', 'none', height=720, width=1280)]}
(d / 'info.json').write_text(json.dumps(info))
(bin / 'yt-dlp').write_text(f'#!/bin/sh\necho "$@" >> {d}/asked\ncat {d}/info.json\n'); (bin / 'yt-dlp').chmod(0o755)
os.environ.update(HOME=str(d), XDG_DATA_HOME=str(d / 'data'), SUPERFETCHER_DOWNLOADS=str(out), SUPERFETCHER_SILENT='1', PATH=f'{bin}:{os.environ["PATH"]}')

app = subprocess.Popen([me, 'app', '--no-open'], stdout=subprocess.PIPE, text=True); door, token = app.stdout.readline().strip().split('/#')
def api(p, body=None):
    r = urllib.request.Request(f'{door}/api/{p}', json.dumps(body).encode() if body is not None else None, {'X-Token': token}); return json.load(urllib.request.urlopen(r, timeout=60))
item = lambda id: next(i for i in api('state')['items'] if i['id'] == id)
def get(at, a, n):
    r = urllib.request.urlopen(urllib.request.Request(at, headers={'Range': f'bytes={a}-{a + n - 1}'}), timeout=60); assert r.status == 206; return r.read()
def wait(id):
    for _ in range(1200):
        i = item(id)
        if i['state'] in ('done', 'failed'): return i
        time.sleep(.1)

id = api('add', {'urls': [at + '/film.mp4']})['id']; time.sleep(1)
p = api('play', {'id': id}); url = p['address']; ok('it gets an address', p['kind'] == 'video/mp4' and url.endswith('/film.mp4'), p)
t = time.time(); same = get(url, 0, 300_000) == big[:300_000]; ok('the beginning, at once', same and time.time() - t < 6, time.time() - t)
t = time.time(); same = get(url, 59_000_000, 1_000_000) == big[59_000_000:]; ok('the end, long before the rest', same and time.time() - t < 5 and item(id)['state'] == 'active', time.time() - t)
t = time.time(); same = get(url, 30_000_000, 2_000_000) == big[30_000_000:32_000_000]; ok('a jump to the middle', same and time.time() - t < 6 and item(id)['state'] == 'active', time.time() - t)
got = urllib.request.urlopen(url, timeout=60).read(); ok('all of it, across the end of the download', got == big)
i = wait(id); ok('and the file is right', i['state'] == 'done' and pathlib.Path(i['path']).read_bytes() == big, i)
ok('still there afterwards', get(url, 12345, 1000) == big[12345:13345])

r = api('look', {'url': 'https://youtu.be/x'}); ok('what a page offers', r['title'] == 'A/B: a test' and [x['q'] for x in r['picks']] == [720] and r['sound'] > 0 and r['thumb'].startswith('data:image/jpeg'), r)
SLOW = 60_000
asked = (d / 'asked').read_text().count('\n')
id = api('add', {'items': [{'url': 'https://youtu.be/x', 'quality': 720, 'name': r['title']}]})['id']
for _ in range(100):
    if item(id)['name'].endswith('.mp4') and item(id).get('done'): break
    time.sleep(.05)
p = api('play', {'id': id}); url = p['address']
t = time.time(); r = subprocess.run(['ffmpeg', '-v', 'error', '-ss', '40', '-i', url, '-t', '2', '-map', '0:v', '-map', '0:a', '-f', 'framemd5', '-'], capture_output=True, text=True)
early = item(id)['state'] == 'active'; SLOW = 400_000; ok('jumping ahead in picture and sound that are still coming', r.returncode == 0 and not r.stderr and r.stdout.count('\n0,') >= 48 and early, r.stderr, early, time.time() - t, r.stdout[-300:])
i = wait(id); made = pathlib.Path(i.get('path', '/')); ok('the page became one file', i['state'] == 'done' and made.name == 'A-B_ a test.mp4' or made.name.startswith('A-B'), i)
ok('without asking the site twice', (d / 'asked').read_text().count('\n') == asked)
md5 = lambda f, *k: subprocess.run(['ffmpeg', '-v', 'error', '-i', str(f), *k, '-c', 'copy', '-f', 'streamhash', '-hash', 'md5', '-'], capture_output=True, text=True).stdout
ok('every frame is the same', md5(made, '-map', '0:v:0', '-map', '0:a') == md5(d / 'whole.mp4', '-map', '0:v:0', '-map', '0:a') != '', md5(made), md5(d / 'whole.mp4'))
ok('whoever is watching can go back to what they jumped over', md5(url, '-map', '0:v:0', '-map', '0:a') == md5(d / 'whole.mp4', '-map', '0:v:0', '-map', '0:a'), md5(url))
probe = lambda f: json.loads(subprocess.run(['ffprobe', '-v', 'error', '-of', 'json', '-show_format', '-show_chapters', '-show_streams', str(f)], capture_output=True, text=True).stdout)
v, w = probe(made), probe(d / 'whole.mp4')
ok('name, person, chapters and cover are in it', v['format']['tags']['title'] == 'A/B: a test' and v['format']['tags']['artist'] == 'Somebody' and [c['tags']['title'] for c in v['chapters']] == ['One', 'Two'] and any(x.get('disposition', {}).get('attached_pic') for x in v['streams']), v)
ok('it is as long as it should be', abs(float(v['format']['duration']) - float(w['format']['duration'])) < .1 and v['streams'][0]['nb_frames'] == '1500', v['format'], v['streams'][0])
full = lambda f: subprocess.run(['ffmpeg', '-v', 'error', '-i', str(f), '-map', '0:v:0', '-f', 'framemd5', '-'], capture_output=True, text=True)
hashes = lambda r: [l.split(',')[-1] for l in r.stdout.splitlines() if l[:1] == '0']; a, b = full(made), full(web / 'v.mp4'); ok('and plays the same', hashes(a) == hashes(b) and len(hashes(a)) == 1500 and not a.stderr, a.stderr[-300:], len(hashes(a)))

id = api('add', {'items': [{'url': 'https://youtu.be/x', 'audio': True}]})['id']; i = wait(id); ok('only the sound', i['state'] == 'done' and i['path'].endswith('.m4a') and md5(i['path'], '-map', '0:a') == md5(d / 'whole.mp4', '-map', '0:a'), i)
cli = lambda *a: subprocess.run([me, *a], capture_output=True, text=True)
r = cli('look', 'https://youtu.be/x'); ok('choices on the command line', r.stdout.startswith('A/B: a test, by Somebody\n  --quality 720  ') and '--audio' in r.stdout and '--cover' in r.stdout, r)
r = cli('add', '--json', '--cover', 'https://youtu.be/x'); i = wait(json.loads(r.stdout)['id']); ok('only the cover', i['state'] == 'done' and pathlib.Path(i['path']).read_bytes() == (web / 'cover.jpg').read_bytes(), r, i)
ask = {'jsonrpc': '2.0', 'id': 1, 'method': 'tools/call', 'params': {'name': 'look', 'arguments': {'url': 'https://youtu.be/x'}}}
r = subprocess.run([me, 'mcp'], input=json.dumps(ask) + '\n', capture_output=True, text=True); ok('and for agents', json.loads(r.stdout)['result']['structuredContent']['picks'][0]['q'] == 720, r)
r = subprocess.run([me, 'play', '--address', at + '/film.mp4'], capture_output=True, text=True); ok('from the command line', r.stdout.startswith('http://127.0.0.1') and get(r.stdout.strip(), 5, 5) == big[5:10], r)
(bin / 'player').write_text(f'#!/bin/sh\necho "$@" > {d}/played\n'); (bin / 'player').chmod(0o755)
SLOW = 300_000
ff('-i', 'whole.mp4', '-c', 'copy', '-f', 'hls', '-hls_time', '4', '-hls_playlist_type', 'vod', '-hls_segment_filename', 'web/s%d.ts', 'web/live.m3u8')
id = api('add', {'items': [{'url': at + '/live.m3u8', 'name': 'Stream.ts'}]})['id']; t = time.time()
while True:
    try: url = api('play', {'id': id})['address']; break
    except urllib.error.HTTPError as e:
        if time.time() - t > 15: ok('a stream gets an address', False, e.read())
        time.sleep(.2)
r = subprocess.Popen(['ffmpeg', '-v', 'error', '-i', url, '-map', '0:v:0', '-f', 'framemd5', '-'], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True); n = 0
for l in r.stdout:
    n += l[:1] == '0'
    if n == 25: early = item(id)['state'] == 'active'
said = r.stderr.read(); ok('a stream plays while it downloads, to its end', early and n == 1500 and not said, early, n, said, item(id))

# In a real browser, over a line of 1 MB/s.
try: from selenium import webdriver
except ImportError: webdriver = print('skip  a browser: no selenium')
if webdriver:
    SLOW, LINE = 1e9, 1_000_000
    ff('-f', 'lavfi', '-i', 'testsrc2=s=1280x720:r=25:d=200', '-f', 'lavfi', '-i', 'sine=440:d=200', '-c:v', 'libx264', '-preset', 'ultrafast', '-b:v', '1300k', '-g', '128', '-c:a', 'aac', 'long.mp4')
    ff('-i', 'long.mp4', '-map', '0:v', '-c', 'copy', '-movflags', apart, 'web/v2.mp4')
    ff('-i', 'long.mp4', '-map', '0:a', '-c', 'copy', '-movflags', apart.replace('frag_keyframe+', ''), '-frag_duration', '10000000', 'web/a2.m4a')
    info |= {'id': 'y', 'title': 'Long', 'duration': 200, 'formats': [f('a2', 'm4a', 'none', 'mp4a.40.2'), f('v2', 'mp4', 'avc1', 'none', height=720, width=1280)]}; (d / 'info.json').write_text(json.dumps(info))
    o = webdriver.ChromeOptions(); [o.add_argument(a) for a in ('--headless=new', '--no-sandbox', '--autoplay-policy=no-user-gesture-required')]
    b = webdriver.Chrome(options=o); js = b.execute_script; b.get(f'{door}/#{token}'); film = "document.querySelector('#player video')"
    id = api('add', {'items': [{'url': 'https://youtu.be/y', 'quality': 720}]})['id']; t = time.time()
    while not js("const b = document.querySelector('[title=Play]'); if (b && state.items.some(i => i.state == 'active')) return b.click(), true"): time.sleep(.1)
    def plays(what, at, most):
        t = time.time()
        while time.time() - t < 40 and not js(f'return {film}.currentTime > {at} && !{film}.seeking'): time.sleep(.1)
        ok(f'in Chrome: {what} ({time.time() - t:.1f} s)', time.time() - t < most, js(f'const v = {film}; return [v.currentTime, v.readyState, v.error?.message, [...Array(v.buffered.length).keys()].map(i => [v.buffered.start(i), v.buffered.end(i)])]'), item(id))
    plays('begins while it downloads', .3, 9)
    for what, at in (('jumps far ahead', 150), ('and back to the middle', 80), ('and to the start', 5)): js(f'{film}.currentTime = {at}'); plays(what, at + .3, 8)
    ok('and it was still downloading', item(id)['state'] == 'active', item(id)); wait(id)
    for at in (120, 40): js(f'{film}.currentTime = {at}'); plays(f'jumps to {at} s after the end of the download', at + .3, 5)
    b.quit()
app.kill()
print('all fine')
