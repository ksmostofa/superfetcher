#!/usr/bin/env python3
"""The same comparison on a simulated line, so every run meets identical conditions.

In the "crawls" case the first connection a tool opens is always a good one, so
single-connection tools are not put at a disadvantage.

  unshare -Urnm sh -c 'mount -t tmpfs none /run && python3 bench/controlled.py'

No root needed. Needs Linux, iproute2 and the netem kernel module. Creates two network
namespaces joined by a virtual cable, shapes it, and removes it afterwards.
"""
import argparse, hashlib, http.server, json, os, pathlib, random, re, shutil, statistics, subprocess, sys, tempfile, threading, time

ME = str(pathlib.Path(__file__).resolve().parent.parent / 'target/release/superfetcher')
URL = 'http://10.77.0.1:8000/'
SIZE = 40_000_000
TOOLS = {
    'curl': lambda u, o: ['/usr/bin/curl', '-qfsS', '-o', o, u],
    'aria2 (16 connections)': lambda u, o: ['aria2c', '--no-conf', '-q', '-x16', '-s16', '-k1M', '--file-allocation=none',
                                            '-d', os.path.dirname(o), '-o', os.path.basename(o), u],
    'superfetcher': lambda u, o: [ME, '-q', '--fresh', '-o', o, u],
}
# name: (netem options, server behaviour)
LINES = {
    'steady: 40 Mbit/s, 40 ms': ('rate 40mbit delay 20ms limit 400', 'plain'),
    'lossy: same with 1% loss': ('rate 40mbit delay 20ms loss 1% limit 400', 'plain'),
    'server allows 300 KB/s per connection': ('rate 40mbit delay 20ms limit 400', 'capped'),
    'every 4th connection crawls at 20 KB/s': ('rate 40mbit delay 20ms limit 400', 'dud'),
}


def serve():
    data = random.Random(1).randbytes(SIZE)
    seen, lock = [0], threading.Lock()

    class H(http.server.BaseHTTPRequestHandler):
        protocol_version = 'HTTP/1.1'
        speed = None

        def log_message(self, *a):
            pass

        def setup(self):
            super().setup()
            with lock:
                seen[0] += 1
                self.nth = seen[0]

        def do_HEAD(self):
            self.do_GET()

        def do_GET(self):
            mode = self.path.split('/')[1]
            if mode == 'reset':
                seen[0] = 0
            if mode != 'reset' and not self.path.endswith('/f'):
                self.send_response(404)
                self.send_header('Content-Length', '0')
                return self.end_headers()
            speed = {'capped': 300_000, 'dud': 20_000 if self.nth % 4 == 3 else None}.get(mode)
            m = re.match(r'bytes=(\d+)-(\d*)', self.headers.get('Range', ''))
            a, b = (int(m[1]), min(int(m[2] or SIZE - 1), SIZE - 1)) if m else (0, SIZE - 1)
            self.send_response(206 if m else 200)
            self.send_header('Accept-Ranges', 'bytes')
            self.send_header('ETag', '"1"')
            if m:
                self.send_header('Content-Range', f'bytes {a}-{b}/{SIZE}')
            self.send_header('Content-Length', str(b - a + 1))
            self.end_headers()
            if self.command == 'HEAD':
                return
            step = 1 << 14 if speed else 1 << 17
            try:
                for i in range(a, b + 1, step):
                    self.wfile.write(data[i:min(i + step, b + 1)])
                    if speed:
                        time.sleep(step / speed)
            except OSError:
                self.close_connection = True

    class S(http.server.ThreadingHTTPServer):
        request_queue_size = 128
        daemon_threads = True

    S(('10.77.0.1', 8000), H).serve_forever()


def sh(c, check=True):
    return subprocess.run(c.split(), check=check, capture_output=not check)


def main():
    a = argparse.ArgumentParser()
    a.add_argument('--rounds', type=int, default=5)
    a.add_argument('--out', default='bench/controlled.json')
    a.add_argument('--tool', default='')
    a.add_argument('--line', default='')
    a.add_argument('--serve', action='store_true')
    a = a.parse_args()
    if a.serve:
        return serve()
    for t in list(TOOLS):
        if a.tool not in t:
            del TOOLS[t]
    for l in list(LINES):
        if a.line not in l:
            del LINES[l]
    want = hashlib.sha256(random.Random(1).randbytes(SIZE)).hexdigest()
    root, res, server = pathlib.Path(tempfile.mkdtemp(prefix='sf-bench-')), [], None
    try:
        for c in ('ip netns add sfa', 'ip netns add sfb', 'ip link add sfa0 netns sfa type veth peer name sfb0 netns sfb',
                  'ip -n sfa addr add 10.77.0.1/24 dev sfa0', 'ip -n sfb addr add 10.77.0.2/24 dev sfb0',
                  'ip -n sfa link set sfa0 up', 'ip -n sfb link set sfb0 up', 'ip -n sfb link set lo up'):
            sh(c)
        server = subprocess.Popen(['ip', 'netns', 'exec', 'sfa', sys.executable, __file__, '--serve'])
        time.sleep(2)
        rx = lambda: int(subprocess.check_output(['ip', 'netns', 'exec', 'sfb', 'cat', '/sys/class/net/sfb0/statistics/rx_bytes']))
        for name, (netem, mode) in LINES.items():
            sh('tc -n sfa qdisc replace dev sfa0 root netem ' + netem)
            sh('tc -n sfb qdisc replace dev sfb0 root netem delay 20ms')
            print(name, flush=True)
            for n in range(a.rounds):
                order = list(TOOLS)[n % len(TOOLS):] + list(TOOLS)[:n % len(TOOLS)]
                for tool in order:
                    out = root / 'f'
                    subprocess.run(['ip', 'netns', 'exec', 'sfb', '/usr/bin/curl', '-s', '-r', '0-0', '-o', '/dev/null', URL + 'reset/f'])
                    before, t = rx(), time.monotonic()
                    try:
                        code = subprocess.run(['ip', 'netns', 'exec', 'sfb', *TOOLS[tool](URL + mode + '/f', str(out))], timeout=400).returncode
                    except subprocess.TimeoutExpired:
                        code = -1
                    secs = time.monotonic() - t
                    time.sleep(.5)
                    ok = code == 0 and hashlib.sha256(out.read_bytes()).hexdigest() == want
                    res.append(dict(line=name, round=n, tool=tool, seconds=round(secs, 2), network_bytes=rx() - before, ok=ok))
                    out.unlink(missing_ok=True)
            for tool in TOOLS:
                r = [x for x in res if x['line'] == name and x['tool'] == tool]
                s = [x['seconds'] for x in r]
                print(f"  {tool:24} median {statistics.median(s):6.2f} s  ({min(s):.2f} to {max(s):.2f})  "
                      f"{statistics.median(x['network_bytes'] for x in r) / 1e6:6.2f} MB  {sum(x['ok'] for x in r)}/{len(r)} correct", flush=True)
            pathlib.Path(a.out).write_text(json.dumps(dict(size=SIZE, runs=res), indent=1))
    finally:
        if server:
            server.kill()
        for n in ('sfa', 'sfb'):
            sh(f'ip netns del {n}', check=False)
        shutil.rmtree(root, ignore_errors=True)


main()
