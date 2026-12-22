#!/usr/bin/env python3
"""Compares superfetcher with other downloaders on real files from real servers.

  python3 bench/bench.py [--rounds N] [--only first,update,repeat] [--out results.json]

Linux only (it reads the network card's own counter). Every tool starts from an
empty folder and an empty index, tools take turns within each round, and every
file is hashed. Other traffic on the machine is counted too, so close things.
Failures are recorded, not hidden.
"""
import argparse, hashlib, json, os, pathlib, platform, shutil, statistics, subprocess, tempfile, time

ME = str(pathlib.Path(__file__).resolve().parent.parent / 'target/release/superfetcher')
TOOLS = {
    'curl': lambda u, o: ['/usr/bin/curl', '-qfsSL', '-o', o, u],
    'wget': lambda u, o: ['/usr/bin/wget', '-q', '-O', o, u],
    'aria2 (16 connections)': lambda u, o: ['aria2c', '--no-conf', '-q', '-x16', '-s16', '-k1M', '--file-allocation=none',
                          '-d', os.path.dirname(o), '-o', os.path.basename(o), u],
    'superfetcher': lambda u, o: [ME, '-q', '-o', o, u],
}
GH = 'https://github.com/{0}/releases/download/{1}'
GRADLE = 'https://services.gradle.org/distributions/gradle-8.10.{}-bin.zip'
FIRST = {
    '2 MB (ripgrep)': GH.format('BurntSushi/ripgrep', '14.1.1/ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz'),
    '35 MB (Termux)': GH.format('termux/termux-app', 'v0.118.3/termux-app_v0.118.3+github-debug_arm64-v8a.apk'),
}


BIG = '548 MB (GPT-2 model)', 'https://huggingface.co/openai-community/gpt2/resolve/main/model.safetensors'


def card():
    for line in open('/proc/net/route').read().splitlines()[1:]:
        f = line.split()
        if f[1] == '00000000':
            return f[0]


COUNTER = f'/sys/class/net/{card()}/statistics/rx_bytes'
rx = lambda: int(open(COUNTER).read())


def sha(p):
    with open(p, 'rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def run(tool, url, out, data):
    out.parent.mkdir(parents=True, exist_ok=True)
    before, t = rx(), time.monotonic()
    code = subprocess.run(TOOLS[tool](url, str(out)), env={**os.environ, 'XDG_DATA_HOME': str(data)}, timeout=1800).returncode
    secs = time.monotonic() - t
    time.sleep(.3)
    ok = code == 0 and out.exists()
    r = {'seconds': round(secs, 3), 'network_bytes': rx() - before, 'ok': ok, 'code': code}
    if ok:
        r |= {'size': out.stat().st_size, 'sha256': sha(out)}
    print(f"  {tool:24} {secs:8.2f} s  {r['network_bytes'] / 1e6:8.2f} MB  {'ok' if ok else 'FAILED'}", flush=True)
    return r


def pypi(project, pattern):
    import re, urllib.request
    v = json.load(urllib.request.urlopen(f'https://pypi.org/pypi/{project}/json'))['releases']
    found = []
    for name, files in v.items():
        if re.fullmatch(r'[\d.]+', name):
            found += [(f['upload_time'], f['url']) for f in files if re.search(pattern, f['filename'])]
    return [u for _, u in sorted(found)[-2:]]


def updates():
    wheel = r'(cp312-cp312|abi3|py3).*(manylinux.*x86_64|none-any)'
    t = 'termux-app_{0}+github-debug_arm64-v8a.apk'
    return {
        'Termux 0.118.2 to 0.118.3': [GH.format('termux/termux-app', f'{v}/' + t.format(v)) for v in ('v0.118.2', 'v0.118.3')],
        'Gradle 8.10.1 to 8.10.2': [GRADLE.format(1), GRADLE.format(2)],
        **{f'{p}, latest two': pypi(p, wheel) for p in ('transformers', 'scipy', 'ruff')},
    }


def main():
    a = argparse.ArgumentParser()
    a.add_argument('--rounds', type=int, default=3)
    a.add_argument('--only', default='first,update,repeat')
    a.add_argument('--out', default='bench/results.json')
    a = a.parse_args()
    root = pathlib.Path(tempfile.mkdtemp(prefix='superfetcher-bench-', dir=os.environ.get('BENCH_DIR')))
    ver = lambda c: subprocess.run([c, '--version'], capture_output=True, text=True).stdout.split('\n')[0]
    res = {'date': time.strftime('%Y-%m-%d %H:%M %Z'), 'system': f'{platform.system()} {platform.machine()}',
           'versions': [ver(c) for c in (ME, '/usr/bin/curl', '/usr/bin/wget', 'aria2c')], 'runs': []}

    def record(kind, name, n, tool, r):
        res['runs'].append({'kind': kind, 'file': name, 'round': n, 'tool': tool, **r})
        pathlib.Path(a.out).write_text(json.dumps(res, indent=1))

    try:
        if 'first' in a.only:
            for name, url in FIRST.items():
                for n in range(a.rounds):
                    print(f'first download: {name}, round {n + 1}', flush=True)
                    order = list(TOOLS)[n % len(TOOLS):] + list(TOOLS)[:n % len(TOOLS)]
                    for tool in order:
                        d = root / 'first'
                        record('first', name, n, tool, run(tool, url, d / 'f', d / 'data'))
                        shutil.rmtree(d)
        if 'update' in a.only or 'repeat' in a.only:
            for name, (old, new) in updates().items():
                d = root / 'update'
                file = lambda u: u.rsplit('/', 1)[1]
                print(f'update: {name}', flush=True)
                run('superfetcher', old, d / file(old), d / 'data')
                record('update', name, 0, 'aria2 (16 connections)', run('aria2 (16 connections)', new, d / 'other' / 'f', d / 'x'))
                record('update', name, 0, 'superfetcher', run('superfetcher', new, d / file(new), d / 'data'))
                print(f'repeat: {name}', flush=True)
                for n in range(a.rounds):
                    record('repeat', name, n, 'superfetcher', run('superfetcher', new, d / f'again{n}', d / 'data'))
                shutil.rmtree(d)
        if 'repeat' in a.only:
            d, (name, url) = root / 'big', BIG
            print(f'repeat: {name}', flush=True)
            record('big', name, 0, 'aria2 (16 connections)', run('aria2 (16 connections)', url, d / 'a' / 'f', d / 'x'))
            shutil.rmtree(d / 'a', ignore_errors=True)
            record('big', name, 0, 'superfetcher', run('superfetcher', url, d / 'f', d / 'data'))
            for n in range(a.rounds):
                record('repeat', name, n, 'superfetcher', run('superfetcher', url, d / f'again{n}', d / 'data'))
    finally:
        shutil.rmtree(root, ignore_errors=True)
    # Every copy of a file must be identical, whichever tool made it.
    for name in {r['file'] for r in res['runs']}:
        sums = {r['sha256'] for r in res['runs'] if r['file'] == name and r['ok']}
        print(('identical   ' if len(sums) == 1 else 'DIFFERENT   ') + name)


main()
