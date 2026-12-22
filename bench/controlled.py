#!/usr/bin/env python3
"""The same comparison on a simulated line, so every run meets identical conditions.

In the "crawls" case the first connection a tool opens is always a good one, so
single-connection tools are not put at a disadvantage.

  unshare -Urnm sh -c 'mount -t tmpfs none /run && python3 bench/controlled.py'

No root needed. Needs Linux, iproute2 and the netem kernel module. Creates two network
namespaces joined by a virtual cable, shapes it, and removes it afterwards.
"""
import argparse, hashlib, http.server, json, os, pathlib, re, shutil, statistics, subprocess, sys, tempfile, threading, time

ME = str(pathlib.Path(__file__).resolve().parent.parent / 'target' / os.environ.get('PROFILE_DIR', 'release') / 'superfetcher')
URL = 'http://10.77.0.1:8000/'
SIZES = {'capped': 20_000_000, 'far': 600_000_000, 'phone': 15_000_000, 'dsl': 8_000_000, 'sat': 20_000_000, 'giga': 600_000_000, 'small': 300_000}
SIZE = lambda mode: SIZES.get(mode, 40_000_000)
RIVALS = pathlib.Path(os.environ.get('RIVALS', pathlib.Path.home() / '.cache/fl-bench/rivals'))
TOOLS = {
    'curl': lambda u, o: ['/usr/bin/curl', '-qfsS', '-o', o, u],
    'aria2 (16 connections)': lambda u, o: ['aria2c', '--no-conf', '-q', '-x16', '-s16', '-k1M', '--file-allocation=none',
                                            '-d', os.path.dirname(o), '-o', os.path.basename(o), u],
    'hydra 1.2.0': lambda u, o: [str(next(RIVALS.glob('hydra/*/hydra'))), '-q', '-O', o, u],
    'surge 0.13.1': lambda u, o: [str(RIVALS / 'surge/surge'), 'fetch', '--quiet', '-o', os.path.dirname(o), '--filename', os.path.basename(o), u],
    'superfetcher': lambda u, o: [ME, '-q', '--fresh', '-o', o, u],
}
# name: (netem options, server behaviour)
LINES = {
    'steady: 40 Mbit/s, 40 ms': ('rate 40mbit delay 20ms limit 400', 'plain'),
    'lossy: same with 1% loss': ('rate 40mbit delay 20ms loss 1% limit 400', 'plain'),
    'server allows 300 KB/s per connection': ('rate 40mbit delay 20ms limit 400', 'capped'),
    'every 4th connection crawls at 20 KB/s': ('rate 40mbit delay 20ms limit 400', 'dud'),
    'fast and far: no limit, 100 ms, 600 MB': ('delay 50ms limit 200000', 'far'),
    'phone data: 15 Mbit/s, 70 ms, jitter, 0.5% loss': ('rate 15mbit delay 35ms 15ms distribution normal loss 0.5% limit 300', 'phone'),
    'dsl: 6 Mbit/s, 30 ms': ('rate 6mbit delay 15ms limit 100', 'dsl'),
    'satellite: 50 Mbit/s, 600 ms': ('rate 50mbit delay 300ms limit 3000', 'sat'),
    'gigabit at home: 1 Gbit/s, 3 ms': ('rate 1gbit delay 1.5ms limit 5000', 'giga'),
    'little file: 0.3 MB at 40 Mbit/s, 40 ms': ('rate 40mbit delay 20ms limit 400', 'small'),
}


def serve():
    whole = memoryview(hashlib.shake_128(b'superfetcher').digest(max(SIZE(m) for _, m in LINES.values())))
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
            size = SIZE(mode)
            data = whole[:size]
            if mode == 'reset':
                seen[0] = 0
            if mode != 'reset' and not self.path.endswith('/f'):
                self.send_response(404)
                self.send_header('Content-Length', '0')
                return self.end_headers()
            speed = {'capped': 300_000, 'dud': 20_000 if self.nth % 4 == 3 else None}.get(mode)
            m = re.match(r'bytes=(\d+)-(\d*)', self.headers.get('Range', ''))
            a, b = (int(m[1]), min(int(m[2] or size - 1), size - 1)) if m else (0, size - 1)
            self.send_response(206 if m else 200)
            self.send_header('Accept-Ranges', 'bytes')
            self.send_header('ETag', '"1"')
            if m:
                self.send_header('Content-Range', f'bytes {a}-{b}/{size}')
            self.send_header('Content-Length', str(b - a + 1))
            self.end_headers()
            if self.command == 'HEAD':
                return
            step = 1 << 14 if speed else 1 << 20
            try:
                for i in range(a, b + 1, step):
                    self.wfile.write(data[i:min(i + step, b + 1)])
                    if speed:
                        time.sleep(step / speed)
            except OSError:
                self.close_connection = True

    class S(http.server.ThreadingHTTPServer):
        def handle_error(self, *a):
            pass  # clients hanging up is normal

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
    a.add_argument('--sums', action='store_true')
    a = a.parse_args()
    for l in list(LINES):
        if a.line not in l:
            del LINES[l]
    if a.serve:
        return serve()
    if a.sums:
        whole = memoryview(hashlib.shake_128(b'superfetcher').digest(max(SIZE(m) for _, m in LINES.values())))
        return print(json.dumps({m: hashlib.sha256(whole[:SIZE(m)]).hexdigest() for _, m in LINES.values()}))
    for t in list(TOOLS):
        if a.tool not in t:
            del TOOLS[t]
    # In a separate process: a child starts out with its parent's memory use.
    sums = subprocess.run([sys.executable, __file__, '--sums', '--line', a.line], capture_output=True, text=True, check=True).stdout
    want = json.loads(sums)
    root, res, server = pathlib.Path(tempfile.mkdtemp(prefix='sf-bench-')), [], None
    try:
        for c in ('ip netns add sfa', 'ip netns add sfb', 'ip link add sfa0 netns sfa type veth peer name sfb0 netns sfb',
                  'ip -n sfa addr add 10.77.0.1/24 dev sfa0', 'ip -n sfb addr add 10.77.0.2/24 dev sfb0',
                  'ip -n sfa link set sfa0 up', 'ip -n sfb link set sfb0 up', 'ip -n sfb link set lo up'):
            sh(c)
        # What most servers use, whatever this computer is set to.
        for n in ('sfa', 'sfb'):
            sh(f'ip netns exec {n} sysctl -qw net.ipv4.tcp_congestion_control=cubic')
        server = subprocess.Popen(['ip', 'netns', 'exec', 'sfa', sys.executable, __file__, '--serve', '--line', a.line])
        while subprocess.run(['ip', 'netns', 'exec', 'sfb', '/usr/bin/curl', '-s', '-r', '0-0', '-o', '/dev/null', URL + 'reset/f']).returncode:
            time.sleep(.5)
        rx = lambda: int(subprocess.check_output(['ip', 'netns', 'exec', 'sfb', 'cat', '/sys/class/net/sfb0/statistics/rx_bytes']))
        for name, (netem, mode) in LINES.items():
            sh('tc -n sfa qdisc replace dev sfa0 root netem ' + netem)
            back = {'far': 'delay 50ms limit 200000', 'phone': 'delay 35ms', 'dsl': 'delay 15ms', 'sat': 'delay 300ms limit 3000', 'giga': 'delay 1.5ms limit 5000'}
            sh('tc -n sfb qdisc replace dev sfb0 root netem ' + back.get(mode, 'delay 20ms'))
            print(name, flush=True)
            for n in range(a.rounds):
                order = list(TOOLS)[n % len(TOOLS):] + list(TOOLS)[:n % len(TOOLS)]
                for tool in order:
                    out = root / 'f'
                    subprocess.run(['ip', 'netns', 'exec', 'sfb', '/usr/bin/curl', '-s', '-r', '0-0', '-o', '/dev/null', URL + 'reset/f'])
                    before, t = rx(), time.monotonic()
                    # The tool's own CPU time and peak memory, measured by the kernel.
                    env = {**os.environ, 'HOME': str(root), 'XDG_DATA_HOME': str(root / 'data'), 'XDG_CONFIG_HOME': str(root / 'config')}
                    p = subprocess.Popen(['ip', 'netns', 'exec', 'sfb', *TOOLS[tool](URL + mode + '/f', str(out))], env=env,
                                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
                    killer = threading.Timer(120, p.kill)
                    killer.start()
                    peak, status, use = [0], None, None

                    def watch():  # ru_maxrss would also count this script, which the child was forked from
                        while not peak[0] < 0:
                            try:
                                m = re.search(r'VmHWM:\s+(\d+)', open(f'/proc/{p.pid}/status').read())
                                if m and '\nName:\tip\n' not in '\n' + open(f'/proc/{p.pid}/status').read():
                                    peak[0] = max(peak[0], int(m[1]))
                            except OSError:
                                return
                            time.sleep(.02)
                    watcher = threading.Thread(target=watch)
                    watcher.start()
                    said = p.stderr.read()
                    _, status, use = os.wait4(p.pid, 0)
                    watcher.join()
                    killer.cancel()
                    code = p.returncode = os.waitstatus_to_exitcode(status)
                    secs = time.monotonic() - t
                    time.sleep(.5)
                    ok = code == 0 and out.is_file()
                    if not ok:
                        print(f'  {tool}: exit {code}, {said.decode(errors="replace").strip()[-300:]}', flush=True)
                    if ok:
                        with open(out, 'rb') as f:
                            ok = hashlib.file_digest(f, 'sha256').hexdigest() == want[mode]
                    res.append(dict(line=name, round=n, tool=tool, seconds=round(secs, 2), network_bytes=rx() - before, ok=ok,
                                    cpu_seconds=round(use.ru_utime + use.ru_stime, 2), peak_memory_mb=round(peak[0] / 1024, 1)))
                    for f in root.iterdir():
                        shutil.rmtree(f) if f.is_dir() else f.unlink()
            for tool in TOOLS:
                r = [x for x in res if x['line'] == name and x['tool'] == tool]
                s = [x['seconds'] for x in r]
                print(f"  {tool:24} median {statistics.median(s):6.2f} s  ({min(s):.2f} to {max(s):.2f})  "
                      f"{statistics.median(x['network_bytes'] for x in r) / 1e6:6.2f} MB  "
                      f"cpu {statistics.median(x['cpu_seconds'] for x in r):5.2f} s  mem {statistics.median(x['peak_memory_mb'] for x in r):5.1f} MB  {sum(x['ok'] for x in r)}/{len(r)} correct", flush=True)
            pathlib.Path(a.out).write_text(json.dumps(dict(runs=res), indent=1))
    finally:
        if server:
            server.kill()
        for n in ('sfa', 'sfb'):
            sh(f'ip netns del {n}', check=False)
        shutil.rmtree(root, ignore_errors=True)


main()
