#!/usr/bin/env python3
"""Everyday trouble: does each downloader end up with the right file?

  python3 bench/life.py [--rounds N] [--tool NAME] [--out FILE]

A local server plays out situations people really meet. Every tool gets the
command its own manual suggests for unreliable downloads, and where a person
would simply run the command again, it is run again. Three things count: is
the file right, how long did it take, and how much was sent for nothing.

A wrong file that the tool calls a success is the worst result there is.
Written by the authors of Superfetcher, so check it: it is short on purpose."""
import argparse, collections, hashlib, http.server, json, os, pathlib, re, shutil, signal, statistics as st, subprocess, tempfile, threading, time

ROOT = pathlib.Path(__file__).resolve().parent.parent
ME = ROOT / 'target' / os.environ.get('PROFILE_DIR', 'release') / 'superfetcher'
RIVALS = pathlib.Path(os.environ.get('RIVALS', pathlib.Path.home() / '.cache/fl-bench/rivals'))
first = lambda *p: next((str(x) for g in p for x in RIVALS.glob(g)), 'missing')
TOOLS = {
    'Superfetcher': lambda u, d: [str(ME), '-q', '-o', f'{d}/file.zip', u],
    'curl': lambda u, d: ['/usr/bin/curl', '-qfsSL', '-C', '-', '--retry', '20', '--retry-all-errors', '--retry-delay', '1', '-o', f'{d}/file.zip', u],
    'wget': lambda u, d: ['/usr/bin/wget', '-q', '-c', '--tries=20', '--waitretry=1', '--retry-connrefused', '--read-timeout=15', '-O', f'{d}/file.zip', u],
    'axel': lambda u, d: ['axel', '-q', '-n', '8', '-o', f'{d}/file.zip', u],
    'aria2': lambda u, d: ['aria2c', '--no-conf', '-q', '-c', '-x8', '-s8', '-k1M', '--max-tries=20', '--retry-wait=1', '--file-allocation=none', '-d', d, '-o', 'file.zip', u],
    'Hydra': lambda u, d: [first('hydra/*/hydra'), '-q', '-O', f'{d}/file.zip', u],
    'Surge': lambda u, d: [first('surge/surge'), 'fetch', '--on-exists', 'rename', '-o', d, '--filename', 'file.zip', u],
}
SIZE = 16_000_000
OLD, NEW = (hashlib.shake_128(s).digest(SIZE) for s in (b'old', b'new'))
SMALL = hashlib.shake_128(b'last week').digest(SIZE * 5 // 8)
SITUATIONS = {
    'plain': 'Nothing goes wrong',
    'killed': 'The computer loses power halfway',
    'outage': 'Wi-Fi drops out for 6 seconds',
    'drops': 'The server hangs up every 1.5 MB',
    'silent': 'One connection goes quiet and stays quiet',
    'busy': 'The server refuses more than 3 connections',
    'noresume': 'The server cannot resume',
    'swapped': 'The file is replaced while downloading',
    'again': 'An older file with the same name is already there',
    'damaged': 'The file arrives damaged, and a checksum is published beside it',
}


class Site:
    def __init__(self, mode):
        self.mode, self.sent, self.live, self.n, self.t0, self.down = mode, 0, 0, 0, time.monotonic(), None
        self.lock = threading.Lock()


def serve(site):
    class H(http.server.BaseHTTPRequestHandler):
        protocol_version = 'HTTP/1.1'

        def log_message(self, *a):
            pass

        def empty(self, code, *head):
            self.send_response(code)
            for k, v in head:
                self.send_header(k, v)
            self.send_header('Content-Length', '0')
            self.end_headers()

        def do_HEAD(self):
            self.do_GET()

        def do_GET(self):
            s, m = site, site.mode
            if m == 'damaged' and self.path == '/file.zip.sha256':
                b = (hashlib.sha256(NEW).hexdigest() + '  file.zip\n').encode()
                self.send_response(200)
                self.send_header('Content-Length', str(len(b)))
                self.end_headers()
                return self.wfile.write(b)
            if self.path != '/file.zip':
                return self.empty(404)
            if m == 'outage' and s.sent > SIZE * .4:
                s.down = s.down or time.monotonic()
                if time.monotonic() - s.down < 6:
                    self.close_connection = True
                    return self.connection.close()
            data = OLD if m == 'swapped' and s.sent < SIZE * .4 else NEW
            tag = '"old"' if data is OLD else '"new"'
            r = re.match(r'bytes=(\d+)-(\d*)', self.headers.get('Range') or '')
            if m == 'noresume' or self.headers.get('If-Range', tag) != tag:
                r = None
            a, b = (int(r[1]), min(int(r[2] or SIZE - 1), SIZE - 1)) if r else (0, SIZE - 1)
            if a >= SIZE:
                return self.empty(416, ('Content-Range', f'bytes */{SIZE}'))
            with s.lock:
                s.live += 1
                s.n += self.command == 'GET'
                live, n = s.live, s.n
            try:
                if m == 'busy' and live > 3:
                    return self.empty(503, ('Retry-After', '1'))
                self.send_response(206 if r else 200)
                if m != 'noresume':
                    self.send_header('Accept-Ranges', 'bytes')
                if r:
                    self.send_header('Content-Range', f'bytes {a}-{b}/{SIZE}')
                self.send_header('ETag', tag)
                self.send_header('Last-Modified', 'Mon, 21 Dec 2026 10:00:00 GMT' if data is OLD else 'Tue, 22 Dec 2026 10:00:00 GMT')
                self.send_header('Content-Length', str(b - a + 1))
                self.end_headers()
                if self.command == 'HEAD':
                    return
                mine = 0
                for i in range(a, b + 1, 32768):
                    # 4 MB/s in all, shared by whoever is connected
                    time.sleep(32768 / 4e6 * max(1, s.live))
                    if m == 'silent' and n == 2 and mine >= 131072:
                        time.sleep(120)
                    if m == 'drops' and mine >= 1_500_000 or m == 'outage' and s.down is None and s.sent > SIZE * .4:
                        s.down = s.down or time.monotonic()
                        self.close_connection = True
                        return self.connection.close()
                    p = data[i:min(i + 32768, b + 1)]
                    if m == 'damaged' and i <= 9_000_000 < i + 32768:
                        p = p[:5] + bytes([p[5] ^ 1]) + p[6:]
                    self.wfile.write(p)
                    mine += len(p)
                    s.sent += len(p)
            except OSError:
                self.close_connection = True
            finally:
                with s.lock:
                    s.live -= 1

    class S(http.server.ThreadingHTTPServer):
        request_queue_size, daemon_threads = 128, True

        def handle_error(self, *a):
            pass
    srv = S(('127.0.0.1', 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def play(tool, mode):
    site = Site(mode)
    srv = serve(site)
    home = tempfile.mkdtemp(prefix='life-')
    out = home + '/out'
    os.mkdir(out)
    env = {**os.environ, 'HOME': home, 'XDG_DATA_HOME': home + '/data', 'XDG_CONFIG_HOME': home + '/config'}
    cmd = TOOLS[tool](f'http://127.0.0.1:{srv.server_port}/file.zip', out)
    if mode == 'again':
        pathlib.Path(out, 'file.zip').write_bytes(SMALL)
    start, code, runs = time.monotonic(), None, 0
    # A person tries again, but not for ever.
    while runs < 5 and time.monotonic() - start < 75:
        if runs and code is not None:
            time.sleep(3)  # they look at the message first
        runs += 1
        log = open(home + '/log', 'w+')
        p = subprocess.Popen(cmd, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        if mode == 'killed' and runs == 1:
            while p.poll() is None and site.sent < SIZE * .5:
                time.sleep(.01)
            os.killpg(p.pid, signal.SIGKILL) if p.poll() is None else None
            p.wait()
            time.sleep(.3)
            continue
        try:
            code = p.wait(max(1, 75 - (time.monotonic() - start)))
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)
            p.wait()
            code = 'too slow'
            break
        if code == 0 or mode == 'damaged':
            break
        # Some tools print the command that resumes. A person would use it.
        log.seek(0)
        hint = re.search(r'resume with: surge (fetch --resume \S+)', log.read())
        if hint:
            cmd = [cmd[0], *hint[1].split()]
    secs = time.monotonic() - start
    # Saving beside an existing file, as file.zip.1 say, is as good as replacing it.
    found = [f.read_bytes() for f in pathlib.Path(out).iterdir() if f.is_file()]
    right = any(b in (OLD, NEW) if mode == 'swapped' else b == NEW for b in found)
    if mode == 'damaged':
        verdict = 'right' if code != 0 else 'WRONG FILE'
    else:
        verdict = 'right' if code == 0 and right else 'WRONG FILE' if code == 0 else 'gave up'
    srv.shutdown()
    shutil.rmtree(home, ignore_errors=True)
    return dict(tool=tool, situation=mode, verdict=verdict, seconds=round(secs, 1), sent=site.sent, runs=runs)


def main():
    a = argparse.ArgumentParser()
    a.add_argument('--rounds', type=int, default=1)
    a.add_argument('--tool', default='')
    a.add_argument('--out', default='bench/life.json')
    a = a.parse_args()
    tools = [t for t in TOOLS if a.tool.lower() in t.lower() and shutil.which(TOOLS[t]('u', 'd')[0])]
    res, lock = [], threading.Lock()

    def one(tool):  # situations in turn, tools side by side: each has its own server
        for _ in range(a.rounds):
            for m in SITUATIONS:
                r = play(tool, m)
                with lock:
                    res.append(r)
    ts = [threading.Thread(target=one, args=(t,)) for t in tools]
    [t.start() for t in ts]
    [t.join() for t in ts]
    pathlib.Path(a.out).write_text(json.dumps(dict(situations=SITUATIONS, runs=res), indent=1))
    print(f"{'':46}" + ''.join(f'{t:>15}' for t in tools))
    for m, about in SITUATIONS.items():
        row = f'{about[:45]:46}'
        for t in tools:
            r = [x for x in res if x['tool'] == t and x['situation'] == m]
            worst = max(r, key=lambda x: ['right', 'gave up', 'WRONG FILE'].index(x['verdict']))['verdict']
            row += f"{st.median(x['seconds'] for x in r):>12.1f} s " if worst == 'right' else f'{worst:>14} '
        print(row)
    print(f"{'right file':46}" + ''.join(f"{sum(x['verdict'] == 'right' for x in res if x['tool'] == t):>11}/{len(SITUATIONS) * a.rounds:<3}" for t in tools))
    extra = lambda t: 100 * (sum(x['sent'] for x in res if x['tool'] == t and x['verdict'] == 'right') / (SIZE * max(1, sum(x['verdict'] == 'right' for x in res if x['tool'] == t))) - 1)
    print(f"{'sent for nothing':46}" + ''.join(f'{extra(t):>13.0f}% ' for t in tools))


main()
