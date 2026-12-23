#!/usr/bin/env python3
"""Speed, data and manners on simulated lines. The rules are in docs/BENCHMARK.md.

  unshare -Urnm sh -c 'mount -t tmpfs none /run && python3 bench/lines.py --rounds 1'

No root needed. Needs Linux, iproute2 and the netem kernel module. Makes two
network namespaces joined by a virtual cable, shapes it, and removes it after."""
import argparse, hashlib, http.server, json, os, pathlib, random, re, shutil, socket, statistics as st, struct, subprocess, sys, tempfile, threading, time
import tools

# name: (Mbit/s, round trip ms, unevenness ms, loss %, server)
LINES = {
    'Fibre': (500, 10, 0, 0, 'plain'),
    'Cable': (100, 25, 0, 0, 'plain'),
    'Slow DSL': (6, 35, 0, 0, 'plain'),
    'Phone, 4G': (25, 60, 10, .3, 'plain'),
    'Busy cafe Wi-Fi': (10, 50, 10, 2, 'plain'),
    'Satellite, low orbit': (100, 45, 5, .5, 'plain'),
    'Satellite, high orbit': (40, 600, 0, 0, 'plain'),
    'Another continent': (100, 220, 0, .1, 'plain'),
    'Host with 1 MB/s per connection': (100, 25, 0, 0, 'capped'),
    'Host with 4 connections at most': (100, 25, 0, 0, 'four'),
}
USEFUL = 1448 / 1514  # what is left of a packet after the addresses
DOC = 2_000_000
HOST, URL = '10.77.0.1', 'http://10.77.0.1:8000/'
WINDOWS = ('Chrome', 'FDM', 'IDM')  # apps that open first; only the download is timed
LATE = ('MDM',)  # looks only twice a second whether it is done, so the moment its file got its name counts instead
LIMIT = int(os.environ.get("LIM", 150))  # seconds, after which a person has given up


def size(line, what):
    return DOC if what == 'document' else int(LINES[line][0] * 1e6 / 8 * 10)


def ideal(line, what):
    mbit, rtt = LINES[line][:2]
    return size(line, what) * 8 / (mbit * 1e6 * USEFUL) + 3 * rtt / 1000


def content(line):
    return hashlib.shake_128(b'the download benchmark').digest(size(line, 'app'))


def serve(line):
    whole, mode = memoryview(content(line)), LINES[line][4]
    live, lock = [0], threading.Lock()

    class H(http.server.BaseHTTPRequestHandler):
        protocol_version = 'HTTP/1.1'

        def log_message(self, *a):
            pass

        def do_HEAD(self):
            self.do_GET()

        def empty(self, code, *head):
            self.send_response(code)
            for h in head:
                self.send_header(*h)
            self.send_header('Content-Length', '0')
            self.end_headers()

        def do_GET(self):
            what = self.path.strip('/')
            if what not in ('document', 'app'):
                return self.empty(404)
            n = size(line, what)
            m = re.match(r'bytes=(\d+)-(\d*)', self.headers.get('Range', ''))
            a, b = (int(m[1]), min(int(m[2] or n - 1), n - 1)) if m else (0, n - 1)
            if a >= n:
                return self.empty(416, ('Content-Range', f'bytes */{n}'))
            with lock:
                live[0] += 1
                many = live[0]
            try:
                if mode == 'four' and many > 4:
                    return self.empty(503, ('Retry-After', '1'))
                self.send_response(206 if m else 200)
                self.send_header('Accept-Ranges', 'bytes')
                self.send_header('ETag', '"1"')
                self.send_header('Content-Type', 'application/octet-stream')
                self.send_header('Content-Disposition', f'attachment; filename="{what}"')
                if m:
                    self.send_header('Content-Range', f'bytes {a}-{b}/{n}')
                self.send_header('Content-Length', str(b - a + 1))
                self.end_headers()
                if self.command == 'HEAD':
                    return
                step, begin = 1 << 14 if mode == 'capped' else 1 << 20, time.monotonic()
                for i in range(a, b + 1, step):
                    self.wfile.write(whole[i:min(i + step, b + 1)])
                    if mode == 'capped':
                        time.sleep(max(0, begin + (i + step - a) / 1e6 - time.monotonic()))
            except OSError:
                self.close_connection = True
            finally:
                with lock:
                    live[0] -= 1

    class S(http.server.ThreadingHTTPServer):
        request_queue_size, daemon_threads = 128, True

        def handle_error(self, *a):
            pass  # clients hanging up is normal
    S((HOST, 8000), H).serve_forever()


PIECE, PARTS, EVERY = 1250, 8, .02  # 10 kB every 20 ms is 4 Mbit/s


def call_out():
    """The other side of the video call. Sends until it is stopped."""
    s, t, n = socket.socket(socket.AF_INET, socket.SOCK_DGRAM), time.monotonic(), 0
    while True:
        now = time.monotonic()
        for part in range(PARTS):
            s.sendto(struct.pack('=Qd', n, now).ljust(PIECE, b'\0'), ('10.77.0.2', 9000))
        n += 1
        time.sleep(max(0, t + n * EVERY - time.monotonic()))


def call_in(out):
    """Writes when each part was sent and how long it took."""
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 1 << 22)
    s.bind(('10.77.0.2', 9000))
    with open(out, 'w', buffering=1) as f:
        while True:
            n, sent = struct.unpack_from('=Qd', s.recv(2048))
            f.write(f'{n} {sent} {time.monotonic() - sent}\n')


def on_time(log, begin, end):
    got = {}
    for l in log.read_text().splitlines():
        p = l.split()
        if len(p) == 3 and begin <= float(p[1]) <= end - .15 and float(p[2]) <= .15:
            got[p[0]] = got.get(p[0], 0) + 1
    # Fewer than half a second says nothing
    due = (end - .15 - begin) / EVERY
    return min(1, sum(v == PARTS for v in got.values()) / due) if due > 25 else None


def sh(c, check=True):
    return subprocess.run(c.split(), check=check, capture_output=not check)


def inside(ns, *c):
    return ['ip', 'netns', 'exec', ns, *c]


def shape(line):
    mbit, rtt, uneven, loss, _ = LINES[line]
    room = lambda ms: max(20, int((rtt / 2 + ms) / 1000 * mbit * 1e6 / 8 / 1514))
    down = f'rate {mbit}mbit delay {rtt / 2}ms' + (f' {uneven}ms distribution normal' if uneven else '') + (f' loss {loss}%' if loss else '')
    sh(f'tc -n sfa qdisc replace dev sfa0 root netem {down} limit {room(50 + 2 * uneven)}')
    sh(f'tc -n sfb qdisc replace dev sfb0 root netem delay {rtt / 2}ms limit 100000')


def run(tool, line, what, root, want):
    """One download. Everything it knew is wiped before and after."""
    out = root / 'out'
    out.mkdir()
    env = {**os.environ, 'HOME': str(root), 'XDG_DATA_HOME': f'{root}/data', 'XDG_CONFIG_HOME': f'{root}/config', 'XDG_CACHE_HOME': f'{root}/cache',
           'XDG_STATE_HOME': f'{root}/state', 'TMPDIR': str(root)}
    if tool in ('FDM', 'IDM'):  # they wait for ever if the computer has no way to the internet, so they are shown one that leads nowhere
        sh('ip -n sfb route replace default via 10.77.0.1')
    rx = lambda: int(subprocess.check_output(inside('sfb', 'cat', '/sys/class/net/sfb0/statistics/rx_bytes')))
    before, begin, clock, peak = rx(), time.monotonic(), time.time(), 0
    p = subprocess.Popen(inside('sfb', *tools.TOOLS[tool](URL + what, str(out), what)), env=env, cwd=root, start_new_session=True,
                         stdin=subprocess.DEVNULL, stdout=open(root / 'said', 'wb'), stderr=subprocess.STDOUT)
    use = None
    while use is None:
        try:
            s = open(f'/proc/{p.pid}/status').read()
            if not s.startswith('Name:\tip\n') and (m := re.search(r'VmHWM:\s+(\d+)', s)):
                peak = max(peak, int(m[1]) / 1024)
        except OSError:
            pass
        pid, status, u = os.wait4(p.pid, os.WNOHANG)
        if pid:
            use, p.returncode = u, os.waitstatus_to_exitcode(status)
        elif time.monotonic() - begin > LIMIT + (20 if tool in WINDOWS else 0):
            os.killpg(p.pid, 9)
        else:
            time.sleep(.01)
    end = time.monotonic()
    secs = end - begin
    said = (root / 'said').read_text(errors='replace')
    if tool in WINDOWS and (m := re.search(r'^seconds ([\d.]+)', said, re.M)):
        secs = float(m[1])
    if tool in LATE and (out / what).exists():
        secs = min(secs, (out / what).stat().st_ctime - clock)
    time.sleep(.3 + LINES[line][1] / 1000)
    sh('ip -n sfb route del default', check=False)
    used = (rx() - before) * USEFUL
    ok = p.returncode == 0 and any(hashlib.file_digest(open(f, 'rb'), 'sha256').hexdigest() == want for f in out.rglob('*') if f.is_file())
    if not ok:
        print(f'  {tool}, {what}: failed after {secs:.0f} s, exit {p.returncode}: {said.strip()[-300:]}', flush=True)
    r = dict(line=line, what=what, tool=tool, ok=ok, seconds=round(secs, 3), ideal=round(ideal(line, what), 3), bytes=size(line, what), received=int(used),
             cpu_seconds=round(use.ru_utime + use.ru_stime, 2), memory_mb=round(peak, 1) if tool not in WINDOWS else None)
    return r, begin if tool in LATE else end - secs, end


def wipe(root):
    for f in root.iterdir():
        shutil.rmtree(f, ignore_errors=True) if f.is_dir() else f.unlink(missing_ok=True)


def main():
    a = argparse.ArgumentParser()
    a.add_argument('--rounds', type=int, default=5)
    a.add_argument('--tool', default='', help='parts of names, with commas')
    a.add_argument('--line', default='', help='part of a name')
    a.add_argument('--what', default='document,app,call')
    a.add_argument('--out', default='bench/lines.json')
    a.add_argument('--serve', help=argparse.SUPPRESS)
    a.add_argument('--sums', help=argparse.SUPPRESS)
    a.add_argument('--call', help=argparse.SUPPRESS)
    a = a.parse_args()
    if a.serve:
        return serve(a.serve)
    if a.call:
        return call_out() if a.call == 'out' else call_in(a.call)
    if a.sums:
        c = memoryview(content(a.sums))
        return print(json.dumps({w: hashlib.sha256(c[:size(a.sums, w)]).hexdigest() for w in ('document', 'app')}))
    names, res, me = tools.pick(a.tool), [], str(pathlib.Path(__file__).resolve())
    root, server = pathlib.Path(tempfile.mkdtemp(prefix='sf-bench-')), None
    (root / 'run').mkdir()
    try:
        for c in ('ip netns add sfa', 'ip netns add sfb', 'ip link add sfa0 netns sfa type veth peer name sfb0 netns sfb',
                  'ip -n sfa addr add 10.77.0.1/24 dev sfa0', 'ip -n sfb addr add 10.77.0.2/24 dev sfb0',
                  # Real packets of real size. Without this Linux sends lumps of 64 kB.
                  'ip -n sfa link set dev sfa0 gso_max_size 1514 gso_max_segs 1', 'ip -n sfb link set dev sfb0 gso_max_size 1514 gso_max_segs 1',
                  'ip -n sfa link set sfa0 up', 'ip -n sfb link set sfb0 up', 'ip -n sfb link set lo up'):
            sh(c)
        for n in ('sfa', 'sfb'):
            sh(f'ip netns exec {n} sysctl -qw net.ipv4.tcp_congestion_control=cubic')
        for line in [l for l in LINES if a.line.lower() in l.lower()]:
            print(f'\n{line}', flush=True)
            # In processes of their own: a child starts with its parent's memory use
            want = json.loads(subprocess.check_output([sys.executable, me, '--sums', line]))
            server = subprocess.Popen(inside('sfa', sys.executable, me, '--serve', line))
            while subprocess.run(inside('sfb', '/usr/bin/curl', '-s', '-m', '2', '-o', '/dev/null', URL)).returncode:
                time.sleep(.3)
            shape(line)
            jobs = [w for w in ('document', 'app', 'call') if w in a.what and (w != 'call' or line == 'Cable')]
            for n in range(a.rounds):
                order = names[:]
                random.Random(f'{line}{n}').shuffle(order)
                for tool in order:
                    for what in jobs:
                        sides = []
                        if what == 'call':
                            log = root / 'call'
                            sides = [subprocess.Popen(inside('sfb', sys.executable, me, '--call', str(log))),
                                     subprocess.Popen(inside('sfa', sys.executable, me, '--call', 'out'))]
                            time.sleep(1)
                        r, begin, end = run(tool, line, 'app' if what == 'call' else what, root / 'run', want['app' if what == 'call' else what])
                        [s.terminate() for s in sides]
                        [s.wait() for s in sides]
                        if what == 'call':
                            r = {**r, 'what': 'call', 'on_time': on_time(log, begin, end) if r['ok'] else None}
                            log.unlink()
                        res.append({**r, 'round': n})
                        wipe(root / 'run')
                pathlib.Path(a.out).write_text(json.dumps(res, indent=0))
            server.kill()
            server.wait()
            for what in jobs:
                print(f'  {what}' + (f'  (limit {ideal(line, what):.2f} s)' if what != 'call' else ''))
                rows = []
                for t in names:
                    r = [x for x in res if (x['line'], x['what'], x['tool']) == (line, what, t)]
                    good = [x for x in r if x['ok']]
                    if not good:
                        rows.append((1e9, f'    {t:13} failed'))
                        continue
                    s = [x['seconds'] for x in good]
                    extra = f"  call on time {st.median(x['on_time'] or 0 for x in good):4.0%}" if what == 'call' else ''
                    rows.append((st.median(s), f"    {t:13}{st.median(s):8.2f} s  ({min(s):.2f} to {max(s):.2f})  data {st.median(x['received'] / x['bytes'] for x in good):.2f}x  "
                                 f"cpu {st.median(x['cpu_seconds'] for x in good):5.2f} s  mem {st.median(x['memory_mb'] or 0 for x in good):4.0f} MB  right {len(good)}/{len(r)}{extra}"))
                print('\n'.join(r for _, r in sorted(rows)), flush=True)
    finally:
        if server:
            server.kill()
        for n in ('sfa', 'sfb'):
            sh(f'ip netns del {n}', check=False)
        shutil.rmtree(root, ignore_errors=True)


main()
